//! Diagnostic log: `%LOCALAPPDATA%\CompactHardwareGauges\diagnostics.log`.
//!
//! The first real Windows test showed `N/A` for both temperatures with no
//! way to tell why. Every sensor failure path now records its reason here
//! (DLL paths tried, NVML return codes, PawnIO open/load errors, elevation
//! state) so a screenshot + this file is enough to diagnose remotely.
//! Logging is best-effort and never blocks or crashes the gauges.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static LAST_MESSAGE: Mutex<Option<String>> = Mutex::new(None);

pub fn log_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("CompactHardwareGauges").join("diagnostics.log"))
}

/// Append one line. Consecutive duplicates are collapsed so a sensor
/// retrying every poll cannot flood the file.
pub fn log(message: &str) {
    {
        let mut last = LAST_MESSAGE.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_deref() == Some(message) {
            return;
        }
        *last = Some(message.to_owned());
    }
    let mut guard = LOG_PATH.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = log_path();
        // Keep the log bounded across runs.
        if let Some(path) = guard.as_ref() {
            if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > 256 * 1024 {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let Some(path) = guard.as_ref() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "[{secs}] {message}");
    }
}
