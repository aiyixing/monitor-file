use chrono::Local;
use glob::Pattern;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use notify_debouncer_mini::{new_debouncer, DebouncedEvent};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FileEventKind {
    Created,
    Modified,
    Deleted,
    Renamed,
    Other,
}

impl From<EventKind> for FileEventKind {
    fn from(kind: EventKind) -> Self {
        match kind {
            EventKind::Create(_) => FileEventKind::Created,
            EventKind::Modify(_) => FileEventKind::Modified,
            EventKind::Remove(_) => FileEventKind::Deleted,
            EventKind::Other => FileEventKind::Other,
            _ => FileEventKind::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEvent {
    pub timestamp: String,
    pub kind: FileEventKind,
    pub paths: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attr: Option<String>,
}

impl From<DebouncedEvent> for FileEvent {
    fn from(event: DebouncedEvent) -> Self {
        FileEvent {
            timestamp: Local::now().to_rfc3339(),
            kind: match event.kind {
                notify_debouncer_mini::DebouncedEventKind::Any => FileEventKind::Other,
                _ => FileEventKind::Other,
            },
            paths: vec![event.path],
            attr: None,
        }
    }
}

impl From<Event> for FileEvent {
    fn from(event: Event) -> Self {
        let kind = FileEventKind::from(event.kind);
        let attr_str = format!("{:?}", event.attrs);
        let attr = if attr_str != "EventAttributes" && !attr_str.is_empty() {
            Some(attr_str)
        } else {
            None
        };

        FileEvent {
            timestamp: Local::now().to_rfc3339(),
            kind,
            paths: event.paths,
            attr,
        }
    }
}

#[derive(Debug, Error)]
pub enum WatcherError {
    #[error("Notify error: {0}")]
    NotifyError(#[from] notify::Error),
    #[error("Glob pattern error: {0}")]
    GlobError(#[from] glob::PatternError),
    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),
    #[error("Channel error: {0}")]
    ChannelError(String),
}

pub struct FileWatcher {
    directory: PathBuf,
    recursive: bool,
    patterns: Vec<Pattern>,
    debounce_ms: u64,
}

impl FileWatcher {
    pub fn new(
        directory: PathBuf,
        recursive: bool,
        pattern_strs: Vec<String>,
        debounce_ms: u64,
    ) -> Result<Self, WatcherError> {
        let patterns: Result<Vec<Pattern>, _> = pattern_strs
            .iter()
            .map(|p| Pattern::new(p))
            .collect();

        Ok(Self {
            directory,
            recursive,
            patterns: patterns?,
            debounce_ms,
        })
    }

    pub fn matches_pattern(&self, path: &PathBuf) -> bool {
        if self.patterns.is_empty() {
            return true;
        }

        for pattern in &self.patterns {
            if pattern.matches_path(path) {
                return true;
            }
            if let Some(file_name) = path.file_name() {
                if let Some(file_name_str) = file_name.to_str() {
                    if pattern.matches(file_name_str) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn watch<F>(&self, mut callback: F) -> Result<(), WatcherError>
    where
        F: FnMut(FileEvent) + Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel();

        let mut debouncer = new_debouncer(
            Duration::from_millis(self.debounce_ms),
            move |res: Result<Vec<DebouncedEvent>, notify::Error>| match res {
                Ok(events) => {
                    for event in events {
                        let _ = tx.send(event);
                    }
                }
                Err(e) => {
                    eprintln!("Watch error: {:?}", e);
                }
            },
        )?;

        let recursive_mode = if self.recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };

        debouncer
            .watcher()
            .watch(&self.directory, recursive_mode)?;

        self.process_events(rx, callback);

        Ok(())
    }

    fn process_events<F>(&self, rx: Receiver<DebouncedEvent>, mut callback: F)
    where
        F: FnMut(FileEvent),
    {
        for event in rx {
            let file_event: FileEvent = event.clone().into();

            let mut should_process = false;
            if self.matches_pattern(&event.path) {
                should_process = true;
            }

            if should_process {
                callback(file_event);
            }
        }
    }

    pub fn watch_with_raw_events<F>(&self, mut callback: F) -> Result<(), WatcherError>
    where
        F: FnMut(FileEvent) + Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel();

        let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            match res {
                Ok(event) => {
                    let _ = tx.send(event);
                }
                Err(e) => {
                    eprintln!("Watch error: {:?}", e);
                }
            }
        })?;

        let recursive_mode = if self.recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };

        watcher.watch(&self.directory, recursive_mode)?;

        for event in rx {
            let file_event: FileEvent = event.clone().into();

            let mut should_process = false;
            for path in &event.paths {
                if self.matches_pattern(path) {
                    should_process = true;
                    break;
                }
            }

            if should_process {
                callback(file_event);
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_file_event_kind_from_event_kind() {
        assert!(matches!(
            FileEventKind::from(EventKind::Create(notify::event::CreateKind::Any)),
            FileEventKind::Created
        ));
        assert!(matches!(
            FileEventKind::from(EventKind::Modify(notify::event::ModifyKind::Any)),
            FileEventKind::Modified
        ));
        assert!(matches!(
            FileEventKind::from(EventKind::Remove(notify::event::RemoveKind::Any)),
            FileEventKind::Deleted
        ));
        assert!(matches!(
            FileEventKind::from(EventKind::Other),
            FileEventKind::Other
        ));
    }

    #[test]
    fn test_file_watcher_new() {
        let temp_dir = TempDir::new().unwrap();
        let patterns = vec!["*.rs".to_string(), "*.toml".to_string()];

        let watcher =
            FileWatcher::new(temp_dir.path().to_path_buf(), true, patterns, 100).unwrap();

        assert!(watcher.recursive);
        assert_eq!(watcher.patterns.len(), 2);
        assert_eq!(watcher.debounce_ms, 100);
    }

    #[test]
    fn test_matches_pattern() {
        let temp_dir = TempDir::new().unwrap();
        let patterns = vec!["*.rs".to_string(), "*.toml".to_string()];

        let watcher =
            FileWatcher::new(temp_dir.path().to_path_buf(), true, patterns, 100).unwrap();

        assert!(watcher.matches_pattern(&PathBuf::from("test.rs")));
        assert!(watcher.matches_pattern(&PathBuf::from("Cargo.toml")));
        assert!(!watcher.matches_pattern(&PathBuf::from("test.txt")));
        assert!(!watcher.matches_pattern(&PathBuf::from("test.rs.bak")));
    }

    #[test]
    fn test_matches_pattern_with_directory() {
        let temp_dir = TempDir::new().unwrap();
        let patterns = vec!["*.rs".to_string()];

        let watcher =
            FileWatcher::new(temp_dir.path().to_path_buf(), true, patterns, 100).unwrap();

        assert!(watcher.matches_pattern(&PathBuf::from("src/main.rs")));
        assert!(watcher.matches_pattern(&PathBuf::from("/absolute/path/to/test.rs")));
    }

    #[test]
    fn test_file_event_json_serialization() {
        let event = FileEvent {
            timestamp: "2024-01-01T00:00:00+00:00".to_string(),
            kind: FileEventKind::Modified,
            paths: vec![PathBuf::from("test.rs")],
            attr: None,
        };

        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"timestamp\":\"2024-01-01T00:00:00+00:00\""));
        assert!(json.contains("\"kind\":\"Modified\""));
        assert!(json.contains("\"paths\":[\"test.rs\"]"));
    }

    #[test]
    fn test_invalid_glob_pattern() {
        let temp_dir = TempDir::new().unwrap();
        let invalid_pattern = vec!["[".to_string()];

        let result = FileWatcher::new(temp_dir.path().to_path_buf(), true, invalid_pattern, 100);

        assert!(result.is_err());
    }
}
