//! Export file name helpers mirroring `src/shared/filename.ts` and
//! `src/main/files.ts`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::{Datelike, Local, TimeZone, Timelike};
use regex::Regex;

static RE_INVALID_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
static RE_WHITESPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static RE_TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[. ]+$").unwrap());
static RE_RESERVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(con|prn|aux|nul|com[1-9]|lpt[1-9])$").unwrap()
});

/// Remove characters that are invalid on Windows and protect reserved names.
pub fn sanitize_export_name(input: &str, fallback: &str) -> String {
    let replaced = RE_INVALID_NAME.replace_all(input, "_");
    let collapsed = RE_WHITESPACE.replace_all(&replaced, " ");
    let trimmed = collapsed.trim();
    let without_trailing = RE_TRAILING.replace_all(trimmed, "");
    let mut name: String = without_trailing.chars().take(80).collect();
    if name.is_empty() {
        name = fallback.to_string();
    }
    if RE_RESERVED.is_match(&name) {
        name = format!("_{name}");
    }
    name
}

/// Append an extension unless the path already ends with it (case-insensitive).
pub fn with_extension(path: &str, extension: &str) -> String {
    if path.to_lowercase().ends_with(&extension.to_lowercase()) {
        path.to_string()
    } else {
        format!("{path}{extension}")
    }
}

/// `YYYY-MM-DD-HHmm` stamp in local time.
pub fn date_stamp_minute(now_ms: i64) -> String {
    let dt = Local
        .timestamp_millis_opt(now_ms)
        .single()
        .unwrap_or_else(|| Local.timestamp_millis_opt(0).unwrap());
    format!(
        "{:04}-{:02}-{:02}-{:02}{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute()
    )
}

/// `YYYY-MM-DD` day key in local time.
pub fn today_key(now_ms: i64) -> String {
    let dt = Local
        .timestamp_millis_opt(now_ms)
        .single()
        .unwrap_or_else(|| Local.timestamp_millis_opt(0).unwrap());
    format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day())
}

/// `YYYY-MM-DD-HHMMSS` stamp used for pre-restore snapshots.
pub fn restore_stamp(now_ms: i64) -> String {
    let dt = Local
        .timestamp_millis_opt(now_ms)
        .single()
        .unwrap_or_else(|| Local.timestamp_millis_opt(0).unwrap());
    format!(
        "{:04}-{:02}-{:02}-{:02}{:02}{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// Write a file via a temporary sibling + rename, like the original exports.
pub fn write_file_atomically(file_path: &Path, contents: &[u8]) -> Result<(), String> {
    let temp_path = temp_sibling(file_path);
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&temp_path).map_err(|e| e.to_string())?;
        file.write_all(contents).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        match std::fs::rename(&temp_path, file_path) {
            Ok(()) => Ok(()),
            Err(rename_err) => {
                if !file_path.exists() {
                    return Err(rename_err.to_string());
                }
                let _ = std::fs::remove_file(file_path);
                std::fs::rename(&temp_path, file_path).map_err(|e| e.to_string())
            }
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    result
}

/// Build a unique temporary sibling path: `<path>.<pid>.<millis>.tmp`.
pub fn temp_sibling(path: &Path) -> PathBuf {
    let millis = crate::now_ms();
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{}.{}.tmp", std::process::id(), millis));
    PathBuf::from(name)
}
