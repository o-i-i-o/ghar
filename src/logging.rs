use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MAX_LOG_BYTES: u64 = 1024 * 1024;

static LOGGER: OnceLock<Logger> = OnceLock::new();

struct Logger {
    file: Option<Mutex<LogFile>>,
    verbose: bool,
}

struct LogFile {
    path: PathBuf,
    file: Option<File>,
    bytes: u64,
}

pub fn init(path: Option<PathBuf>, verbose: bool) -> Result<(), String> {
    let file = match path {
        Some(path) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    format!("cannot create log directory {}: {e}", parent.display())
                })?;
            }
            Some(Mutex::new(open_log(&path)?))
        }
        None => None,
    };
    LOGGER
        .set(Logger { file, verbose })
        .map_err(|_| "logger already initialized".into())
}

fn open_log(path: &Path) -> Result<LogFile, String> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot open log {}: {e}", path.display()))?;
    let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    Ok(LogFile {
        path: path.to_path_buf(),
        file: Some(file),
        bytes,
    })
}

pub fn info(message: &str) {
    write("INFO", message);
}

pub fn warn(message: &str) {
    write("WARN", message);
}

pub fn debug(message: &str) {
    if LOGGER.get().is_some_and(|logger| logger.verbose) {
        write("DEBUG", message);
    }
}

fn write(level: &str, message: &str) {
    let line = format!("{} [{level}] {message}\n", timestamp());
    // A Windows service may have no console/stderr. Logging must never panic
    // merely because the optional stderr sink is unavailable.
    let _ = io::stderr().write_all(line.as_bytes());
    if let Some(logger) = LOGGER.get()
        && let Some(file) = &logger.file
        && let Ok(mut log) = file.lock()
    {
        if log.bytes.saturating_add(line.len() as u64) > MAX_LOG_BYTES {
            rotate(&mut log);
        }
        if let Some(file) = log.file.as_mut()
            && file.write_all(line.as_bytes()).is_ok()
        {
            log.bytes = log.bytes.saturating_add(line.len() as u64);
        }
    }
}

fn rotate(log: &mut LogFile) {
    let backup = log.path.with_file_name(format!(
        "{}.1",
        log.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("ghar.log")
    ));
    if let Some(file) = log.file.take() {
        let _ = file.sync_all();
    }
    let _ = std::fs::remove_file(&backup);
    if std::fs::rename(&log.path, &backup).is_err() {
        // If rotation fails, truncate only ghar's own log to keep it bounded.
        let _ = std::fs::remove_file(&log.path);
    }
    match open_log(&log.path) {
        Ok(new_log) => *log = new_log,
        Err(_) => {
            log.file = None;
            log.bytes = 0;
        }
    }
}

fn timestamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil date conversion (Howard Hinnant's algorithm), no time crate.
    let days = (seconds / 86_400) as i64;
    let remainder = seconds % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        remainder / 3600,
        (remainder % 3600) / 60,
        remainder % 60
    )
}

#[allow(dead_code)]
pub fn stderr(message: &str) {
    let _ = io::stderr().write_all(message.as_bytes());
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => { $crate::logging::info(&format!($($arg)*)) };
}
#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => { $crate::logging::warn(&format!($($arg)*)) };
}
#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => { $crate::logging::debug(&format!($($arg)*)) };
}
