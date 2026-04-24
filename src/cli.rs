use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Command {
    Help { pretty: bool },
    Config(ConfigCommand),
    Watch(WatchCommand),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigCommand {
    pub config_file: PathBuf,
    pub pretty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchCommand {
    pub directory: PathBuf,
    pub recursive: bool,
    pub patterns: Vec<String>,
    pub pretty: bool,
}

impl Default for WatchCommand {
    fn default() -> Self {
        Self {
            directory: PathBuf::from("."),
            recursive: true,
            patterns: vec!["*".to_string()],
            pretty: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliResult<T> {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

impl<T> CliResult<T> {
    pub fn success(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
            help: None,
        }
    }

    pub fn error(message: String) -> Self {
        Self {
            success: false,
            data: None,
            error: Some(message),
            help: None,
        }
    }

    pub fn help(message: String) -> Self {
        Self {
            success: true,
            data: None,
            error: None,
            help: Some(message),
        }
    }
}

fn extract_format_option<'a>(args: &'a [&'a str]) -> (Vec<&'a str>, bool) {
    let mut filtered = Vec::new();
    let mut pretty = false;

    for arg in args {
        if *arg == "--format" {
            pretty = true;
        } else {
            filtered.push(*arg);
        }
    }

    (filtered, pretty)
}

pub fn parse_args(args: &[String]) -> CliResult<Command> {
    let args: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (filtered_args, pretty) = extract_format_option(&args);

    if filtered_args.is_empty() {
        let mut cmd = WatchCommand::default();
        cmd.pretty = pretty;
        return CliResult::success(Command::Watch(cmd));
    }

    match filtered_args[0] {
        "help" => CliResult::success(Command::Help { pretty }),
        "config" => {
            if filtered_args.len() < 2 {
                return CliResult::error("配置文件路径缺失".to_string());
            }
            CliResult::success(Command::Config(ConfigCommand {
                config_file: PathBuf::from(filtered_args[1]),
                pretty,
            }))
        }
        _ => parse_watch_command(&filtered_args, pretty),
    }
}

fn parse_watch_command(args: &[&str], pretty: bool) -> CliResult<Command> {
    let mut cmd = WatchCommand::default();
    cmd.pretty = pretty;

    if args.is_empty() {
        return CliResult::success(Command::Watch(cmd));
    }

    cmd.directory = PathBuf::from(args[0]);

    if args.len() > 1 {
        match args[1].to_lowercase().as_str() {
            "true" | "yes" | "1" => cmd.recursive = true,
            "false" | "no" | "0" => cmd.recursive = false,
            _ => {
                return CliResult::error(format!(
                    "无效的递归参数: '{}', 应为 true/false",
                    args[1]
                ));
            }
        }
    }

    if args.len() > 2 {
        cmd.patterns = args[2..].iter().map(|s| s.to_string()).collect();
    }

    CliResult::success(Command::Watch(cmd))
}

pub fn help_text() -> String {
    r#"
Rust 文件监控 CLI 工具

命令格式 (按顺序参数，不使用 -- 或 -):

1. 无参数 - 监控当前目录，递归监控，所有文件
   monitor-file

2. 监控指定目录
   monitor-file <目录路径>
   示例: monitor-file ./src

3. 监控指定目录，设置是否递归
   monitor-file <目录路径> <true|false>
   示例: monitor-file ./src true
   示例: monitor-file ./docs false

4. 监控指定目录，设置递归，指定文件过滤模式
   monitor-file <目录路径> <true|false> <模式1> <模式2> ...
   示例: monitor-file ./src true *.rs *.toml
   示例: monitor-file ./static false *.css *.js

5. 使用配置文件
   monitor-file config <配置文件路径>
   示例: monitor-file config monitor-config.toml

6. 显示帮助
   monitor-file help

选项参数:
  --format    格式化 JSON 输出，使其更易读
              可以放在任何位置
  示例: monitor-file --format
        monitor-file ./src --format
        monitor-file ./src true *.rs --format
        monitor-file config monitor-config.toml --format

配置文件格式 (TOML):
[watch]
directory = "./src"
recursive = true
patterns = ["*.rs", "*.toml"]
debounce_ms = 100

[log]
file = "monitor.log"
level = "info"

输出格式 (JSON):
- 正常事件: {"timestamp":"...","kind":"Modified","paths":["..."]}
- 错误输出: {"success":false,"error":"错误信息"}
- 帮助输出: {"success":true,"help":"帮助内容"}

使用 --format 后格式化输出示例:
{
  "timestamp": "2024-01-01T00:00:00+08:00",
  "kind": "Modified",
  "paths": [
    "./src/main.rs"
  ]
}

日志文件格式 (每行一个 JSON):
{"timestamp":"...","level":"info","message":"..."}
"#
    .trim()
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_string_vec(strs: &[&str]) -> Vec<String> {
        strs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn test_parse_no_args() {
        let args = to_string_vec(&[]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("."));
            assert!(cmd.recursive);
            assert_eq!(cmd.patterns, vec!["*".to_string()]);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_help() {
        let args = to_string_vec(&["help"]);
        let result = parse_args(&args);

        assert!(result.success);
        assert!(matches!(result.data, Some(Command::Help { pretty: false })));
    }

    #[test]
    fn test_parse_help_with_format() {
        let args = to_string_vec(&["help", "--format"]);
        let result = parse_args(&args);

        assert!(result.success);
        assert!(matches!(result.data, Some(Command::Help { pretty: true })));
    }

    #[test]
    fn test_parse_help_with_format_at_start() {
        let args = to_string_vec(&["--format", "help"]);
        let result = parse_args(&args);

        assert!(result.success);
        assert!(matches!(result.data, Some(Command::Help { pretty: true })));
    }

    #[test]
    fn test_parse_config() {
        let args = to_string_vec(&["config", "test-config.toml"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Config(cmd)) = result.data {
            assert_eq!(cmd.config_file, PathBuf::from("test-config.toml"));
        } else {
            panic!("Expected Config command");
        }
    }

    #[test]
    fn test_parse_config_missing_file() {
        let args = to_string_vec(&["config"]);
        let result = parse_args(&args);

        assert!(!result.success);
        assert!(result.error.is_some());
    }

    #[test]
    fn test_parse_watch_directory() {
        let args = to_string_vec(&["./src"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("./src"));
            assert!(cmd.recursive);
            assert_eq!(cmd.patterns, vec!["*".to_string()]);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_watch_recursive_true() {
        let args = to_string_vec(&["./src", "true"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert!(cmd.recursive);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_watch_recursive_false() {
        let args = to_string_vec(&["./src", "false"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert!(!cmd.recursive);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_watch_recursive_invalid() {
        let args = to_string_vec(&["./src", "maybe"]);
        let result = parse_args(&args);

        assert!(!result.success);
        assert!(result.error.is_some());
    }

    #[test]
    fn test_parse_watch_with_patterns() {
        let args = to_string_vec(&["./src", "true", "*.rs", "*.toml"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("./src"));
            assert!(cmd.recursive);
            assert_eq!(
                cmd.patterns,
                vec!["*.rs".to_string(), "*.toml".to_string()]
            );
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_cli_result_success_json() {
        let result = CliResult::success("test data");
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("\"success\":true"));
        assert!(json.contains("\"data\":\"test data\""));
    }

    #[test]
    fn test_cli_result_error_json() {
        let result: CliResult<()> = CliResult::error("something went wrong".to_string());
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("\"success\":false"));
        assert!(json.contains("\"error\":\"something went wrong\""));
    }

    #[test]
    fn test_cli_result_help_json() {
        let result: CliResult<()> = CliResult::help("help content".to_string());
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("\"success\":true"));
        assert!(json.contains("\"help\":\"help content\""));
    }

    #[test]
    fn test_help_text_contains_examples() {
        let help = help_text();
        assert!(help.contains("monitor-file ./src"));
        assert!(help.contains("monitor-file ./src true *.rs *.toml"));
        assert!(help.contains("monitor-file config"));
        assert!(help.contains("配置文件格式"));
        assert!(help.contains("输出格式"));
        assert!(help.contains("--format"));
    }

    #[test]
    fn test_parse_format_option_no_args() {
        let args = to_string_vec(&["--format"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("."));
            assert!(cmd.recursive);
            assert_eq!(cmd.patterns, vec!["*".to_string()]);
            assert!(cmd.pretty);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_format_option_with_directory() {
        let args = to_string_vec(&["./src", "--format"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("./src"));
            assert!(cmd.pretty);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_format_option_at_start() {
        let args = to_string_vec(&["--format", "./src", "true", "*.rs"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("./src"));
            assert!(cmd.recursive);
            assert_eq!(cmd.patterns, vec!["*.rs".to_string()]);
            assert!(cmd.pretty);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_format_option_at_middle() {
        let args = to_string_vec(&["./src", "--format", "true", "*.rs"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("./src"));
            assert!(cmd.recursive);
            assert_eq!(cmd.patterns, vec!["*.rs".to_string()]);
            assert!(cmd.pretty);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_format_option_at_end() {
        let args = to_string_vec(&["./src", "true", "*.rs", "--format"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert_eq!(cmd.directory, PathBuf::from("./src"));
            assert!(cmd.recursive);
            assert_eq!(cmd.patterns, vec!["*.rs".to_string()]);
            assert!(cmd.pretty);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_parse_format_option_with_config() {
        let args = to_string_vec(&["config", "test-config.toml", "--format"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Config(cmd)) = result.data {
            assert_eq!(cmd.config_file, PathBuf::from("test-config.toml"));
            assert!(cmd.pretty);
        } else {
            panic!("Expected Config command");
        }
    }

    #[test]
    fn test_parse_format_option_with_config_at_start() {
        let args = to_string_vec(&["--format", "config", "test-config.toml"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Config(cmd)) = result.data {
            assert_eq!(cmd.config_file, PathBuf::from("test-config.toml"));
            assert!(cmd.pretty);
        } else {
            panic!("Expected Config command");
        }
    }

    #[test]
    fn test_pretty_default_false() {
        let args = to_string_vec(&["./src"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Watch(cmd)) = result.data {
            assert!(!cmd.pretty);
        } else {
            panic!("Expected Watch command");
        }
    }

    #[test]
    fn test_config_pretty_default_false() {
        let args = to_string_vec(&["config", "test-config.toml"]);
        let result = parse_args(&args);

        assert!(result.success);
        if let Some(Command::Config(cmd)) = result.data {
            assert!(!cmd.pretty);
        } else {
            panic!("Expected Config command");
        }
    }
}
