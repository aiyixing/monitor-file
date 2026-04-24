mod cli;
mod config;
mod logger;
mod watcher;

use cli::{parse_args, CliResult, Command, help_text};
use config::{Config, default_config_path};
use logger::{Logger, LogLevel, info_with_data, error};
use watcher::{FileWatcher, FileEvent};

fn print_json<T: serde::Serialize>(value: &T) {
    match serde_json::to_string(value) {
        Ok(json) => println!("{}", json),
        Err(e) => eprintln!(
            "{{\"success\":false,\"error\":\"{}\"}}",
            e.to_string().replace('\"', "\\\"")
        ),
    }
}

fn print_error(message: &str) {
    let result: CliResult<()> = CliResult::error(message.to_string());
    print_json(&result);
}

fn print_help() {
    let result: CliResult<()> = CliResult::help(help_text());
    print_json(&result);
}

fn run_watch(config: &Config) -> anyhow::Result<()> {
    let watcher = FileWatcher::new(
        config.watch.directory.clone(),
        config.watch.recursive,
        config.watch.patterns.clone(),
        config.watch.debounce_ms,
    )?;

    info_with_data(
        "开始监控目录",
        serde_json::json!({
            "directory": config.watch.directory,
            "recursive": config.watch.recursive,
            "patterns": config.watch.patterns,
        }),
    );

    watcher.watch(|event: FileEvent| {
        print_json(&event);
        info_with_data(
            "文件事件",
            serde_json::json!({
                "kind": format!("{:?}", event.kind),
                "paths": event.paths,
            }),
        );
    })?;

    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parse_result = parse_args(&args);

    if !parse_result.success {
        print_error(&parse_result.error.unwrap_or_else(|| "未知错误".to_string()));
        std::process::exit(1);
    }

    let command = parse_result.data.unwrap();

    let config = match &command {
        Command::Help => {
            print_help();
            return;
        }
        Command::Config(config_cmd) => {
            match Config::from_file(&config_cmd.config_file) {
                Ok(c) => c,
                Err(e) => {
                    print_error(&format!("无法加载配置文件: {}", e));
                    std::process::exit(1);
                }
            }
        }
        Command::Watch(watch_cmd) => {
            let default_path = default_config_path();
            let mut config = Config::from_file_or_default(&default_path);

            if args.len() > 0 && args[0] != "config" && args[0] != "help" {
                config.watch.directory = watch_cmd.directory.clone();
                config.watch.recursive = watch_cmd.recursive;
                config.watch.patterns = watch_cmd.patterns.clone();
            }

            config
        }
    };

    let log_level = LogLevel::from_str(&config.log.level);
    Logger::init(config.log.file.clone(), log_level);

    info_with_data(
        "配置已加载",
        serde_json::json!({
            "watch": config.watch,
            "log": {
                "file": config.log.file,
                "level": config.log.level,
            },
        }),
    );

    match run_watch(&config) {
        Ok(_) => {}
        Err(e) => {
            error(&format!("监控错误: {}", e));
            print_error(&format!("监控错误: {}", e));
            std::process::exit(1);
        }
    }
}
