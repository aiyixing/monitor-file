use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

lazy_static::lazy_static! {
    static ref LOGGER: Mutex<Option<Logger>> = Mutex::new(None);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "trace" => LogLevel::Trace,
            "debug" => LogLevel::Debug,
            "warn" => LogLevel::Warn,
            "error" => LogLevel::Error,
            _ => LogLevel::Info,
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            LogLevel::Trace => "trace",
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
        }
    }

    pub fn to_u8(&self) -> u8 {
        match self {
            LogLevel::Trace => 0,
            LogLevel::Debug => 1,
            LogLevel::Info => 2,
            LogLevel::Warn => 3,
            LogLevel::Error => 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

pub struct Logger {
    file_path: PathBuf,
    level: LogLevel,
}

impl Logger {
    pub fn new(file_path: PathBuf, level: LogLevel) -> Self {
        Logger { file_path, level }
    }

    pub fn init(file_path: PathBuf, level: LogLevel) {
        let logger = Logger::new(file_path, level);
        let mut global_logger = LOGGER.lock().unwrap();
        *global_logger = Some(logger);
    }

    pub fn log(&self, level: LogLevel, message: &str, data: Option<serde_json::Value>) {
        if level.to_u8() < self.level.to_u8() {
            return;
        }

        let entry = LogEntry {
            timestamp: Local::now().to_rfc3339(),
            level: level.as_str().to_string(),
            message: message.to_string(),
            data,
        };

        let json = match serde_json::to_string(&entry) {
            Ok(j) => j,
            Err(_) => return,
        };

        let mut file = match OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file_path)
        {
            Ok(f) => f,
            Err(_) => return,
        };

        let _ = writeln!(file, "{}", json);
    }
}

pub fn log(level: LogLevel, message: &str, data: Option<serde_json::Value>) {
    let global_logger = LOGGER.lock().unwrap();
    if let Some(logger) = &*global_logger {
        logger.log(level, message, data);
    }
}

pub fn trace(message: &str) {
    log(LogLevel::Trace, message, None);
}

pub fn trace_with_data(message: &str, data: serde_json::Value) {
    log(LogLevel::Trace, message, Some(data));
}

pub fn debug(message: &str) {
    log(LogLevel::Debug, message, None);
}

pub fn debug_with_data(message: &str, data: serde_json::Value) {
    log(LogLevel::Debug, message, Some(data));
}

pub fn info(message: &str) {
    log(LogLevel::Info, message, None);
}

pub fn info_with_data(message: &str, data: serde_json::Value) {
    log(LogLevel::Info, message, Some(data));
}

pub fn warn(message: &str) {
    log(LogLevel::Warn, message, None);
}

pub fn warn_with_data(message: &str, data: serde_json::Value) {
    log(LogLevel::Warn, message, Some(data));
}

pub fn error(message: &str) {
    log(LogLevel::Error, message, None);
}

pub fn error_with_data(message: &str, data: serde_json::Value) {
    log(LogLevel::Error, message, Some(data));
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_log_level_from_str() {
        assert!(matches!(LogLevel::from_str("trace"), LogLevel::Trace));
        assert!(matches!(LogLevel::from_str("DEBUG"), LogLevel::Debug));
        assert!(matches!(LogLevel::from_str("Info"), LogLevel::Info));
        assert!(matches!(LogLevel::from_str("WARN"), LogLevel::Warn));
        assert!(matches!(LogLevel::from_str("error"), LogLevel::Error));
        assert!(matches!(LogLevel::from_str("unknown"), LogLevel::Info));
    }

    #[test]
    fn test_log_level_as_str() {
        assert_eq!(LogLevel::Trace.as_str(), "trace");
        assert_eq!(LogLevel::Debug.as_str(), "debug");
        assert_eq!(LogLevel::Info.as_str(), "info");
        assert_eq!(LogLevel::Warn.as_str(), "warn");
        assert_eq!(LogLevel::Error.as_str(), "error");
    }

    #[test]
    fn test_logger_log() {
        let temp_dir = TempDir::new().unwrap();
        let log_file = temp_dir.path().join("test.log");

        let logger = Logger::new(log_file.clone(), LogLevel::Debug);
        logger.log(LogLevel::Info, "Test message", None);

        let content = std::fs::read_to_string(&log_file).unwrap();
        assert!(content.contains("Test message"));
        assert!(content.contains("info"));
    }

    #[test]
    fn test_logger_level_filter() {
        let temp_dir = TempDir::new().unwrap();
        let log_file = temp_dir.path().join("test.log");

        let logger = Logger::new(log_file.clone(), LogLevel::Warn);
        logger.log(LogLevel::Info, "This should not be logged", None);
        logger.log(LogLevel::Warn, "This should be logged", None);

        let content = std::fs::read_to_string(&log_file).unwrap();
        assert!(!content.contains("This should not be logged"));
        assert!(content.contains("This should be logged"));
    }

    #[test]
    fn test_log_entry_json_serialization() {
        let entry = LogEntry {
            timestamp: "2024-01-01T00:00:00+00:00".to_string(),
            level: "info".to_string(),
            message: "Test".to_string(),
            data: Some(serde_json::json!({"key": "value"})),
        };

        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains("\"timestamp\":\"2024-01-01T00:00:00+00:00\""));
        assert!(json.contains("\"level\":\"info\""));
        assert!(json.contains("\"message\":\"Test\""));
        assert!(json.contains("\"data\":"));
    }
}
