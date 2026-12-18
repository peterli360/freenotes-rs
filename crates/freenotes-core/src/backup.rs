//! Backup payload validation mirroring `src/shared/backup.ts`.

use serde_json::Value;

use crate::model::{Folder, Note, NotebookData};
use crate::settings::normalize_settings;

const MAX_COUNT: usize = 1_000_000;

fn is_record(value: &Value) -> bool {
    value.is_object()
}

fn is_finite_number(value: &Value) -> bool {
    value.is_number()
}

fn json_number_eq(value: &Value, target: f64) -> bool {
    value.as_f64().map(|n| n == target).unwrap_or(false)
}

/// Structural validation of a notebook payload. Mirrors `isNotebookData`.
pub fn is_notebook_data(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if !obj.get("version").is_some_and(|v| json_number_eq(v, 1.0)) {
        return false;
    }
    let Some(folders) = obj.get("folders").and_then(Value::as_array) else {
        return false;
    };
    let Some(notes) = obj.get("notes").and_then(Value::as_array) else {
        return false;
    };
    if folders.len() > MAX_COUNT || notes.len() > MAX_COUNT {
        return false;
    }
    let Some(settings) = obj.get("settings").filter(|v| is_record(v)) else {
        return false;
    };

    let folders_ok = folders.iter().all(|folder| {
        let Some(f) = folder.as_object() else {
            return false;
        };
        f.get("id").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
            && f.get("name").and_then(Value::as_str).is_some()
            && f.get("createdAt").is_some_and(is_finite_number)
    });
    if !folders_ok {
        return false;
    }

    let notes_ok = notes.iter().all(|note| {
        let Some(n) = note.as_object() else {
            return false;
        };
        n.get("id").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
            && n.get("folderId").and_then(Value::as_str).is_some()
            && n.get("title").and_then(Value::as_str).is_some()
            && n.get("content").and_then(Value::as_str).is_some()
            && n.get("text").and_then(Value::as_str).is_some()
            && n.get("pinned").and_then(Value::as_bool).is_some()
            && n.get("createdAt").is_some_and(is_finite_number)
            && n.get("updatedAt").is_some_and(is_finite_number)
            && match n.get("deletedAt") {
                Some(Value::Null) => true,
                Some(v) => is_finite_number(v),
                None => false,
            }
    });
    if !notes_ok {
        return false;
    }

    let Some(s) = settings.as_object() else {
        return false;
    };
    ["theme", "sortBy", "sortDir"]
        .iter()
        .all(|key| s.get(*key).and_then(Value::as_str).is_some())
}

/// Convert an already validated notebook JSON value into typed data.
/// Settings are run through `normalize_settings` like the original code.
pub fn notebook_data_from_value(value: &Value) -> Result<NotebookData, String> {
    if !is_notebook_data(value) {
        return Err("备份内容不完整或格式不正确。".to_string());
    }
    let bad = || "备份内容不完整或格式不正确。".to_string();
    let folders: Vec<Folder> = value
        .get("folders")
        .cloned()
        .ok_or_else(bad)
        .and_then(|v| serde_json::from_value(v).map_err(|_| bad()))?;
    let notes: Vec<Note> = value
        .get("notes")
        .cloned()
        .ok_or_else(bad)
        .and_then(|v| serde_json::from_value(v).map_err(|_| bad()))?;
    let settings = normalize_settings(value.get("settings").unwrap_or(&Value::Null));
    Ok(NotebookData {
        version: 1,
        folders,
        notes,
        settings,
    })
}

/// Import either a FreeNotes backup envelope (v1) or a bare `notes-data.json`.
/// Mirrors `extractNotebookData`.
pub fn extract_notebook_data(value: &Value) -> Result<NotebookData, String> {
    if let Some(obj) = value.as_object() {
        if let Some(format) = obj.get("format") {
            if format.as_str() != Some("freenotes-backup") {
                return Err("这不是 FreeNotes 备份文件。".to_string());
            }
            let version = obj.get("formatVersion");
            if !version.is_some_and(|v| json_number_eq(v, 1.0)) {
                if version.is_some_and(|v| json_number_eq(v, 2.0)) {
                    return Err("这是备份包内的索引文件，请选择 .freenotes.zip 完整备份。".to_string());
                }
                return Err("备份格式版本不受支持，请升级 FreeNotes 后再试。".to_string());
            }
            let data = obj.get("data").ok_or_else(|| "备份内容不完整或格式不正确。".to_string())?;
            if !is_notebook_data(data) {
                return Err("备份内容不完整或格式不正确。".to_string());
            }
            return notebook_data_from_value(data);
        }
    }

    if !is_notebook_data(value) {
        return Err("备份内容不完整或格式不正确。".to_string());
    }
    notebook_data_from_value(value)
}

/// Parse raw JSON backup text. Mirrors `parseBackupContent`.
pub fn parse_backup_content(raw: &str) -> Result<NotebookData, String> {
    let parsed: Value =
        serde_json::from_str(raw).map_err(|_| "备份文件不是有效的 JSON。".to_string())?;
    extract_notebook_data(&parsed)
}

/// Validation of an attachment record inside a V2 backup manifest.
pub fn is_attachment_record(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    obj.get("id").and_then(Value::as_str).is_some()
        && obj.get("relativePath").and_then(Value::as_str).is_some()
        && obj.get("fileName").and_then(Value::as_str).is_some()
        && obj.get("mimeType").and_then(Value::as_str).is_some()
        && obj.get("byteSize").is_some_and(is_finite_number)
        && obj.get("sha256").and_then(Value::as_str).is_some()
        && obj.get("createdAt").is_some_and(is_finite_number)
}
