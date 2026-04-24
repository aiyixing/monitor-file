use chrono::Local;
use glob::Pattern;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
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

    pub fn new(kind: FileEventKind, paths: Vec<PathBuf>) -> Self {
        FileEvent {
            timestamp: Local::now().to_rfc3339(),
            kind,
            paths,
            attr: None,
        }
    }

    pub fn first_path(&self) -> Option<&PathBuf> {
        self.paths.first()
    }
}

fn normalize_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let path_str = path.to_string_lossy();
        let normalized = path_str.replace("/", "\\");
        PathBuf::from(normalized)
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

#[derive(Debug, Clone)]
struct BufferedEvent {
    event: FileEvent,
    received_at: Instant,
}

pub struct EventAggregator {
    debounce_ms: u64,
    buffer: VecDeque<BufferedEvent>,
}

impl EventAggregator {
    pub fn new(debounce_ms: u64) -> Self {
        Self {
            debounce_ms,
            buffer: VecDeque::new(),
        }
    }

    pub fn add_event(&mut self, event: FileEvent) {
        self.buffer.push_back(BufferedEvent {
            event,
            received_at: Instant::now(),
        });
    }

    pub fn flush_ready(&mut self, now: Instant) -> Vec<FileEvent> {
        let debounce_duration = Duration::from_millis(self.debounce_ms);
        
        let ready_indices: Vec<usize> = self
            .buffer
            .iter()
            .enumerate()
            .filter(|(_, be)| now.duration_since(be.received_at) >= debounce_duration)
            .map(|(i, _)| i)
            .collect();

        if ready_indices.is_empty() {
            return vec![];
        }

        let ready_events: Vec<BufferedEvent> = self
            .buffer
            .drain(..=ready_indices[ready_indices.len() - 1])
            .collect();

        self.aggregate_events(ready_events)
    }

    fn aggregate_events(&self, events: Vec<BufferedEvent>) -> Vec<FileEvent> {
        if events.is_empty() {
            return vec![];
        }

        let mut path_events: HashMap<PathBuf, Vec<BufferedEvent>> = HashMap::new();

        for be in events {
            if let Some(path) = be.event.first_path() {
                path_events
                    .entry(path.clone())
                    .or_default()
                    .push(be);
            }
        }

        let mut result = Vec::new();

        for (path, events_for_path) in path_events {
            let aggregated = self.aggregate_events_for_path(path, events_for_path);
            result.extend(aggregated);
        }

        result.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        result
    }

    fn aggregate_events_for_path(
        &self,
        path: PathBuf,
        events: Vec<BufferedEvent>,
    ) -> Vec<FileEvent> {
        if events.is_empty() {
            return vec![];
        }

        let kinds: Vec<FileEventKind> = events.iter().map(|be| be.event.kind.clone()).collect();

        if self.is_save_operation(&kinds) {
            return vec![FileEvent::new(FileEventKind::Modified, vec![path])];
        }

        if self.is_rename_operation(&kinds) {
            let first_event = events.first().unwrap();
            let timestamp = first_event.event.timestamp.clone();
            let paths: Vec<PathBuf> = events
                .iter()
                .flat_map(|be| be.event.paths.clone())
                .collect();
            return vec![FileEvent {
                timestamp,
                kind: FileEventKind::Renamed,
                paths,
                attr: None,
            }];
        }

        let mut deduplicated: HashMap<FileEventKind, BufferedEvent> = HashMap::new();

        for be in events {
            let kind = be.event.kind.clone();
            deduplicated.insert(kind, be);
        }

        let mut result: Vec<FileEvent> = deduplicated
            .into_values()
            .map(|be| be.event)
            .collect();

        result.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        result
    }

    fn is_save_operation(&self, kinds: &[FileEventKind]) -> bool {
        if kinds.len() < 2 {
            return false;
        }

        let has_deleted = kinds.contains(&FileEventKind::Deleted);
        let has_created = kinds.contains(&FileEventKind::Created);
        let has_modified = kinds.contains(&FileEventKind::Modified);

        if has_deleted && has_created {
            if kinds.first() == Some(&FileEventKind::Deleted) {
                return true;
            }
        }

        if has_created && has_modified && kinds.first() == Some(&FileEventKind::Created) {
            return true;
        }

        if has_modified && kinds.len() >= 2 && kinds.windows(2).all(|w| w[0] == FileEventKind::Modified && w[1] == FileEventKind::Modified) {
            return true;
        }

        false
    }

    fn is_rename_operation(&self, _kinds: &[FileEventKind]) -> bool {
        false
    }

    pub fn has_pending(&self) -> bool {
        !self.buffer.is_empty()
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

    pub fn watch<F>(&self, callback: F) -> Result<(), WatcherError>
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
        let mut aggregator = EventAggregator::new(self.debounce_ms);
        let tick_duration = Duration::from_millis(self.debounce_ms / 2);

        loop {
            match rx.recv_timeout(tick_duration) {
                Ok(event) => {
                    let file_event = FileEvent::from_raw_event(event);
                    
                    let mut should_process = false;
                    for path in &file_event.paths {
                        if self.matches_pattern(path) {
                            should_process = true;
                            break;
                        }
                    }

                    if should_process {
                        aggregator.add_event(file_event);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    let events = aggregator.flush_ready(now);
                    for event in events {
                        callback(event);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break;
                }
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

    #[test]
    fn test_event_aggregator_new() {
        let aggregator = EventAggregator::new(100);
        assert_eq!(aggregator.debounce_ms, 100);
        assert!(!aggregator.has_pending());
    }

    #[test]
    fn test_event_aggregator_add_event() {
        let mut aggregator = EventAggregator::new(100);
        let event = FileEvent::new(FileEventKind::Modified, vec![PathBuf::from("test.rs")]);

        assert!(!aggregator.has_pending());
        aggregator.add_event(event);
        assert!(aggregator.has_pending());
    }

    #[test]
    fn test_event_aggregator_flush_not_ready() {
        let mut aggregator = EventAggregator::new(100);
        let event = FileEvent::new(FileEventKind::Modified, vec![PathBuf::from("test.rs")]);

        aggregator.add_event(event);
        let now = Instant::now();
        let flushed = aggregator.flush_ready(now);

        assert!(flushed.is_empty());
        assert!(aggregator.has_pending());
    }

    #[test]
    fn test_event_aggregator_flush_ready() {
        let mut aggregator = EventAggregator::new(100);
        let event = FileEvent::new(FileEventKind::Modified, vec![PathBuf::from("test.rs")]);

        aggregator.add_event(event);
        
        let later = Instant::now() + Duration::from_millis(200);
        let flushed = aggregator.flush_ready(later);

        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].kind, FileEventKind::Modified);
        assert!(!aggregator.has_pending());
    }

    #[test]
    fn test_aggregate_save_operation_deleted_created_modified() {
        let aggregator = EventAggregator::new(100);
        let path = PathBuf::from("test.png");

        let event1 = FileEvent::new(FileEventKind::Deleted, vec![path.clone()]);
        let event2 = FileEvent::new(FileEventKind::Created, vec![path.clone()]);
        let event3 = FileEvent::new(FileEventKind::Modified, vec![path.clone()]);

        let buffered_events = vec![
            BufferedEvent { event: event1, received_at: Instant::now() },
            BufferedEvent { event: event2, received_at: Instant::now() },
            BufferedEvent { event: event3, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events_for_path(path, buffered_events);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, FileEventKind::Modified);
    }

    #[test]
    fn test_aggregate_save_operation_deleted_created() {
        let aggregator = EventAggregator::new(100);
        let path = PathBuf::from("test.png");

        let event1 = FileEvent::new(FileEventKind::Deleted, vec![path.clone()]);
        let event2 = FileEvent::new(FileEventKind::Created, vec![path.clone()]);

        let buffered_events = vec![
            BufferedEvent { event: event1, received_at: Instant::now() },
            BufferedEvent { event: event2, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events_for_path(path, buffered_events);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, FileEventKind::Modified);
    }

    #[test]
    fn test_aggregate_save_operation_created_modified() {
        let aggregator = EventAggregator::new(100);
        let path = PathBuf::from("test.png");

        let event1 = FileEvent::new(FileEventKind::Created, vec![path.clone()]);
        let event2 = FileEvent::new(FileEventKind::Modified, vec![path.clone()]);

        let buffered_events = vec![
            BufferedEvent { event: event1, received_at: Instant::now() },
            BufferedEvent { event: event2, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events_for_path(path, buffered_events);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, FileEventKind::Modified);
    }

    #[test]
    fn test_aggregate_real_delete() {
        let aggregator = EventAggregator::new(100);
        let path = PathBuf::from("test.png");

        let event = FileEvent::new(FileEventKind::Deleted, vec![path.clone()]);

        let buffered_events = vec![
            BufferedEvent { event, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events_for_path(path, buffered_events);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, FileEventKind::Deleted);
    }

    #[test]
    fn test_aggregate_real_create() {
        let aggregator = EventAggregator::new(100);
        let path = PathBuf::from("test.png");

        let event = FileEvent::new(FileEventKind::Created, vec![path.clone()]);

        let buffered_events = vec![
            BufferedEvent { event, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events_for_path(path, buffered_events);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, FileEventKind::Created);
    }

    #[test]
    fn test_aggregate_real_modify() {
        let aggregator = EventAggregator::new(100);
        let path = PathBuf::from("test.png");

        let event = FileEvent::new(FileEventKind::Modified, vec![path.clone()]);

        let buffered_events = vec![
            BufferedEvent { event, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events_for_path(path, buffered_events);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, FileEventKind::Modified);
    }

    #[test]
    fn test_aggregate_multiple_files() {
        let aggregator = EventAggregator::new(100);

        let path1 = PathBuf::from("file1.png");
        let path2 = PathBuf::from("file2.png");

        let event1 = FileEvent::new(FileEventKind::Deleted, vec![path1.clone()]);
        let event2 = FileEvent::new(FileEventKind::Created, vec![path1.clone()]);
        let event3 = FileEvent::new(FileEventKind::Modified, vec![path2.clone()]);

        let buffered_events = vec![
            BufferedEvent { event: event1, received_at: Instant::now() },
            BufferedEvent { event: event2, received_at: Instant::now() },
            BufferedEvent { event: event3, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events(buffered_events);

        assert_eq!(result.len(), 2);
        
        let kinds: Vec<FileEventKind> = result.iter().map(|e| e.kind.clone()).collect();
        assert!(kinds.contains(&FileEventKind::Modified));
        assert_eq!(kinds.iter().filter(|&k| k == &FileEventKind::Modified).count(), 2);
    }

    #[test]
    fn test_aggregate_deduplicate_same_kind() {
        let aggregator = EventAggregator::new(100);
        let path = PathBuf::from("test.png");

        let event1 = FileEvent::new(FileEventKind::Modified, vec![path.clone()]);
        let event2 = FileEvent::new(FileEventKind::Modified, vec![path.clone()]);

        let buffered_events = vec![
            BufferedEvent { event: event1, received_at: Instant::now() },
            BufferedEvent { event: event2, received_at: Instant::now() },
        ];

        let result = aggregator.aggregate_events_for_path(path, buffered_events);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, FileEventKind::Modified);
    }

    #[test]
    fn test_is_save_operation() {
        let aggregator = EventAggregator::new(100);

        assert!(aggregator.is_save_operation(&[FileEventKind::Deleted, FileEventKind::Created]));
        assert!(aggregator.is_save_operation(&[FileEventKind::Deleted, FileEventKind::Created, FileEventKind::Modified]));
        assert!(aggregator.is_save_operation(&[FileEventKind::Created, FileEventKind::Modified]));
        
        assert!(!aggregator.is_save_operation(&[FileEventKind::Deleted]));
        assert!(!aggregator.is_save_operation(&[FileEventKind::Created]));
        assert!(!aggregator.is_save_operation(&[FileEventKind::Modified]));
        assert!(!aggregator.is_save_operation(&[FileEventKind::Created, FileEventKind::Deleted]));
    }

    #[test]
    fn test_file_event_first_path() {
        let event_with_paths = FileEvent::new(
            FileEventKind::Modified,
            vec![PathBuf::from("file1.rs"), PathBuf::from("file2.rs")],
        );
        assert_eq!(event_with_paths.first_path(), Some(&PathBuf::from("file1.rs")));

        let event_empty = FileEvent {
            timestamp: "2024-01-01T00:00:00+00:00".to_string(),
            kind: FileEventKind::Modified,
            paths: vec![],
            attr: None,
        };
        assert_eq!(event_empty.first_path(), None);
    }
}
