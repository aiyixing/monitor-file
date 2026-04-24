use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    pub watch: WatchConfig,
    pub log: LogConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchConfig {
    pub directory: PathBuf,
    pub recursive: bool,
    pub patterns: Vec<String>,
    pub debounce_ms: u64,
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            directory: PathBuf::from("."),
            recursive: true,
            patterns: vec!["*".to_string()],
            debounce_ms: 100,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogConfig {
    pub file: PathBuf,
    pub level: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            file: PathBuf::from("monitor.log"),
            level: "info".to_string(),
        }
    }
}

impl Config {
    pub fn from_file(path: &PathBuf) -> anyhow::Result<Self> {
        let contents = std::fs::read_to_string(path)?;
        let config: Config = toml::from_str(&contents)?;
        Ok(config)
    }

    pub fn from_file_or_default(path: &PathBuf) -> Self {
        match Self::from_file(path) {
            Ok(config) => config,
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &PathBuf) -> anyhow::Result<()> {
        let toml = toml::to_string_pretty(self)?;
        std::fs::write(path, toml)?;
        Ok(())
    }
}

pub fn default_config_path() -> PathBuf {
    PathBuf::from("monitor-config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert!(config.watch.directory == PathBuf::from("."));
        assert!(config.watch.recursive);
        assert!(config.watch.patterns.contains(&"*".to_string()));
        assert!(config.watch.debounce_ms == 100);
        assert!(config.log.file == PathBuf::from("monitor.log"));
        assert!(config.log.level == "info");
    }

    #[test]
    fn test_config_save_and_load() {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join("test-config.toml");

        let mut config = Config::default();
        config.watch.directory = PathBuf::from("/test/path");
        config.watch.recursive = false;
        config.watch.patterns = vec!["*.rs".to_string(), "*.toml".to_string()];
        config.log.file = PathBuf::from("test.log");
        config.log.level = "debug".to_string();

        config.save(&config_path).unwrap();

        let loaded_config = Config::from_file(&config_path).unwrap();
        assert!(loaded_config.watch.directory == PathBuf::from("/test/path"));
        assert!(!loaded_config.watch.recursive);
        assert!(loaded_config.watch.patterns.len() == 2);
        assert!(loaded_config.log.file == PathBuf::from("test.log"));
        assert!(loaded_config.log.level == "debug");
    }

    #[test]
    fn test_config_from_file_or_default() {
        let temp_dir = TempDir::new().unwrap();
        let nonexistent_path = temp_dir.path().join("nonexistent.toml");

        let config = Config::from_file_or_default(&nonexistent_path);
        assert!(config.watch.directory == PathBuf::from("."));
        assert!(config.watch.recursive);
    }
}
