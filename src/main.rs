#[macro_use]
mod logging;
mod config;
mod daemon;
mod dns;
mod hosts;
mod ipv6;
mod platform;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use config::{CleanupSettings, Config, resolve_config_path};

const USAGE: &str = "\
ghar 0.1.0 - GitHub auto resolver

Usage:
  ghar run     [--config FILE]   Run continuously (service entry point)
  ghar once    [--config FILE]   Resolve and update hosts once
  ghar once    [--config FILE] --dry-run
  ghar remove  [--config FILE] [--dry-run]
  ghar validate [--config FILE]
  ghar version

If no command is given, 'run' is used. Configuration defaults to
/etc/ghar/config.toml on Linux and %ProgramData%\\ghar\\config.toml on Windows.
A ghar.toml next to the executable is used when the system config is absent.
";

struct Args {
    command: String,
    config: Option<PathBuf>,
    dry_run: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut raw = std::env::args().skip(1);
    let first = raw.next();
    let (command, mut rest) = match first.as_deref() {
        Some(
            value @ ("run" | "once" | "remove" | "validate" | "version" | "help" | "--help" | "-h"
            | "--version" | "-V"),
        ) => (value.to_string(), raw.collect::<Vec<_>>().into_iter()),
        Some(other) if other.starts_with('-') => (
            "run".to_string(),
            std::iter::once(other.to_string())
                .chain(raw)
                .collect::<Vec<_>>()
                .into_iter(),
        ),
        Some(other) => return Err(format!("unknown command: {other}")),
        None => ("run".to_string(), raw.collect::<Vec<_>>().into_iter()),
    };

    let mut config = None;
    let mut dry_run = false;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--config" | "-c" => {
                let value = rest.next().ok_or("--config requires a file path")?;
                if config.is_some() {
                    return Err("--config specified more than once".into());
                }
                config = Some(PathBuf::from(value));
            }
            "--dry-run" => dry_run = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    if dry_run && !matches!(command.as_str(), "once" | "remove") {
        return Err("--dry-run is only valid with 'once' or 'remove'".into());
    }
    Ok(Args {
        command,
        config,
        dry_run,
    })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("ghar: {error}\nTry 'ghar --help' for usage.");
            return ExitCode::from(2);
        }
    };
    if matches!(args.command.as_str(), "version" | "--version" | "-V") {
        println!("ghar {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if matches!(args.command.as_str(), "help" | "--help" | "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    let explicit_config = args.config.is_some() || std::env::var_os("GHAR_CONFIG").is_some();
    let path = resolve_config_path(args.config);

    #[cfg(windows)]
    if args.command == "run" {
        return match platform::service::run(path, daemon::run_path) {
            Ok(code) => ExitCode::from(code as u8),
            Err(error) => {
                eprintln!("ghar: {error}");
                ExitCode::from(1)
            }
        };
    }

    let result = match args.command.as_str() {
        "run" => return ExitCode::from(daemon::run_path(path) as u8),
        "validate" => match Config::load(&path) {
            Ok(_) => Ok(()),
            Err(error) => {
                eprintln!("[ERROR] {error}");
                return ExitCode::from(2);
            }
        },
        "once" => {
            let config = match load_logged(&path) {
                Ok(config) => config,
                Err(code) => return code,
            };
            daemon::tick(&config, args.dry_run, false).map(|_| ())
        }
        "remove" => {
            let settings = match CleanupSettings::load(&path, !explicit_config) {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!("[ERROR] {error}");
                    return ExitCode::from(2);
                }
            };
            hosts::remove(&settings.hosts_path(), settings.backup_count, args.dry_run).map(|_| ())
        }
        other => Err(format!("unsupported command: {other}")),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[ERROR] {error}");
            ExitCode::from(1)
        }
    }
}

fn load_logged(path: &Path) -> Result<Config, ExitCode> {
    let config = Config::load(path).map_err(|error| {
        eprintln!("[ERROR] {error}");
        ExitCode::from(2)
    })?;
    crate::logging::init(config.log_path.clone(), config.verbose).map_err(|error| {
        eprintln!("[ERROR] {error}");
        ExitCode::from(2)
    })?;
    Ok(config)
}
