use chrono::Local;
use glob::Pattern;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum FileEventKind {
    Created,
    Modified,
    Deleted,
    Renamed,
    Other,
}

impl std::fmt::Display for FileEventKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileEventKind::Created => write!(f, "Created"),
            FileEventKind::Modified => write!(f, "Modified"),
            FileEventKind::Deleted => write!(f, "Deleted"),
            FileEventKind::Renamed => write!(f, "Renamed"),
            FileEventKind::Other => write!(f, "Other"),
        }
    }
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

impl FileEvent {
    pub fn from_raw_event(event: Event) -> Self {
        let kind = FileEventKind::from(event.kind);
        let attr_str = format!("{:?}", event.attrs);
        let attr = if attr_str != "EventAttributes" && !attr_str.is_empty() {
            Some(attr_str)
        } else {
            None
        };

        let normalized_paths: Vec<PathBuf> = event
            .paths
            .into_iter()
            .map(normalize_path)
            .collect();

        FileEvent {
            timestamp: Local::now().to_rfc3339(),
            kind,
            paths: normalized_paths,
            attr,
        }
    }
}

fn normalize_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if path.starts_with("/") || path.starts_with("\\") {
            let path_str = path.to_string_lossy();
            let normalized = path_str.replace("/", "\\");
            PathBuf::from(normalized)
        } else {
            let path_str = path.to_string_lossy();
            let normalized = path_str.replace("/", "\\");
            PathBuf::from(normalized)
        }
    }
    #[cfg(not(windows))]
    {
        let path_str = path.to_string_lossy();
        let normalized = path_str.replace("\\", "/");
        PathBuf::from(normalized)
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

struct EventDeduplicator {
    debounce_ms: u64,
    last_events: HashMap<(PathBuf, FileEventKind), Instant>,
}

impl EventDeduplicator {
    fn new(debounce_ms: u64) -> Self {
        Self {
            debounce_ms,
            last_events: HashMap::new(),
        }
    }

    fn should_emit(&mut self, event: &FileEvent) -> bool {
        let now = Instant::now();
        let debounce_duration = Duration::from_millis(self.debounce_ms);

        self.last_events
            .retain(|_, time| now.duration_since(*time) < debounce_duration);

        for path in &event.paths {
            let key = (path.clone(), event.kind.clone());
            if let Some(last_time) = self.last_events.get(&key) {
                if now.duration_since(*last_time) < debounce_duration {
                    return false;
                }
            }
        }

        for path in &event.paths {
            let key = (path.clone(), event.kind.clone());
            self.last_events.insert(key, now);
        }

        true
    }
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
        let (tx, rx) = channel();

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

        self.process_events(rx, callback);

        Ok(())
    }

    fn process_events<F>(&self, rx: Receiver<Event>, mut callback: F)
    where
        F: FnMut(FileEvent),
    {
        let mut deduplicator = EventDeduplicator::new(self.debounce_ms);

        for event in rx {
            let file_event = FileEvent::from_raw_event(event);

            let mut should_process = false;
            for path in &file_event.paths {
                if self.matches_pattern(path) {
                    should_process = true;
                    break;
                }
            }

            if should_process && deduplicator.should_emit(&file_event) {
                callback(file_event);
            }
        }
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

    #[test]
    fn test_deduplicator_should_emit() {
        let mut deduplicator = EventDeduplicator::new(100);

        let event1 = FileEvent {
            timestamp: "2024-01-01T00:00:00+00:00".to_string(),
            kind: FileEventKind::Modified,
            paths: vec![PathBuf::from("test.rs")],
            attr: None,
        };

        let event2 = FileEvent {
            timestamp: "2024-01-01T00:00:00+00:00".to_string(),
            kind: FileEventKind::Modified,
            paths: vec![PathBuf::from("test.rs")],
            attr: None,
        };

        assert!(deduplicator.should_emit(&event1));
        assert!(!deduplicator.should_emit(&event2));
    }

    #[test]
    fn test_deduplicator_different_kinds() {
        let mut deduplicator = EventDeduplicator::new(100);

        let event1 = FileEvent {
            timestamp: "2024-01-01T00:00:00+00:00".to_string(),
            kind: FileEventKind::Created,
            paths: vec![PathBuf::from("test.rs")],
            attr: None,
        };

        let event2 = FileEvent {
            timestamp: "2024-01-01T00:00:00+00:00".to_string(),
            kind: FileEventKind::Modified,
            paths: vec![PathBuf::from("test.rs")],
            attr: None,
        };

        assert!(deduplicator.should_emit(&event1));
        assert!(deduplicator.should_emit(&event2));
    }

    #[test]
    fn test_normalize_path_windows() {
        #[cfg(windows)]
        {
            let path = PathBuf::from("c:/pic\\test.png");
            let normalized = normalize_path(path);
            let path_str = normalized.to_string_lossy();
            assert!(!path_str.contains("/"));
            assert!(path_str.contains("\\"));
        }
    }

    #[test]
    fn test_normalize_path_unix() {
        #[cfg(not(windows))]
        {
            let path = PathBuf::from("/home\\user/test.txt");
            let normalized = normalize_path(path);
            let path_str = normalized.to_string_lossy();
            assert!(!path_str.contains("\\"));
            assert!(path_str.contains("/"));
        }
    }

    #[test]
    fn test_file_event_kind_display() {
        assert_eq!(FileEventKind::Created.to_string(), "Created");
        assert_eq!(FileEventKind::Modified.to_string(), "Modified");
        assert_eq!(FileEventKind::Deleted.to_string(), "Deleted");
        assert_eq!(FileEventKind::Renamed.to_string(), "Renamed");
        assert_eq!(FileEventKind::Other.to_string(), "Other");
    }
}
