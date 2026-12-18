//! V2 ZIP backup bundles mirroring `src/main/backupBundle.ts`.
//!
//! Layout:
//! ```text
//! FreeNotes-backup-YYYY-MM-DD-HHmm.freenotes.zip
//! ├── backup.json          (FreeNotesBackupV2 envelope)
//! └── attachments/...      (raw attachment files)
//! ```

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::{Datelike, Local, TimeZone, Timelike};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::attachments::{referenced_attachment_paths, AttachmentStore};
use crate::backup::{is_attachment_record, is_notebook_data, notebook_data_from_value};
use crate::database::NotebookDatabase;
use crate::files::date_stamp_minute;
use crate::model::{AttachmentRecord, FreeNotesBackupV2, NotebookData};

const MANIFEST_NAME: &str = "backup.json";

static RE_DAY_DB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^notes-\d{4}-\d{2}-\d{2}\.db$").unwrap());

/// `FreeNotes-backup-YYYY-MM-DD-HHmm.freenotes.zip`
pub fn backup_default_filename(now_ms: i64) -> String {
    format!("FreeNotes-backup-{}.freenotes.zip", date_stamp_minute(now_ms))
}

fn zip_datetime(ms: i64) -> zip::DateTime {
    match Local.timestamp_millis_opt(ms).single() {
        Some(dt) => zip::DateTime::from_date_and_time(
            dt.year().clamp(1980, 2107) as u16,
            dt.month() as u8,
            dt.day() as u8,
            dt.hour() as u8,
            dt.minute() as u8,
            dt.second().min(58) as u8,
        )
        .unwrap_or_default(),
        None => zip::DateTime::default(),
    }
}

fn sha256_bytes(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn sha256_file(file_path: &Path) -> Result<String, String> {
    let mut file = File::open(file_path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Write a V2 bundle archive to `output_path` atomically.
pub fn write_backup_zip(
    output_path: &Path,
    backup: &FreeNotesBackupV2,
    attachments: &[AttachmentRecord],
    store: &AttachmentStore,
) -> Result<(), String> {
    let millis = crate::now_ms();
    let temp_path = format!(
        "{}.{}.{}.tmp",
        output_path.display(),
        std::process::id(),
        millis
    );
    let write = || -> Result<(), String> {
        let file = File::create(&temp_path).map_err(|e| e.to_string())?;
        let mut zip = ZipWriter::new(file);
        let now_opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o600)
            .last_modified_time(zip_datetime(millis));
        zip.start_file(MANIFEST_NAME, now_opts)
            .map_err(|e| e.to_string())?;
        let manifest = serde_json::to_vec(backup).map_err(|e| e.to_string())?;
        zip.write_all(&manifest).map_err(|e| e.to_string())?;

        for attachment in attachments {
            let attachment_path = store.resolve_relative_path(&attachment.relative_path)?;
            if !attachment_path.exists() {
                return Err(format!("备份附件缺失：{}", attachment.relative_path));
            }
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(0o600)
                .last_modified_time(zip_datetime(attachment.created_at));
            zip.start_file(attachment.relative_path.as_str(), options)
                .map_err(|e| e.to_string())?;
            let mut source = File::open(&attachment_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut source, &mut zip).map_err(|e| e.to_string())?;
        }
        let file = zip.finish().map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);

        match std::fs::rename(&temp_path, output_path) {
            Ok(()) => Ok(()),
            Err(rename_error) => {
                if !output_path.exists() {
                    return Err(rename_error.to_string());
                }
                let _ = std::fs::remove_file(output_path);
                std::fs::rename(&temp_path, output_path).map_err(|e| e.to_string())
            }
        }
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    result
}

/// Build and write the complete backup bundle for `data` to `output_path`.
/// Only attachments referenced by notes are included, mirroring the original
/// `exportBackupBundle`.
pub fn export_backup_to(
    data: &NotebookData,
    store: &AttachmentStore,
    db: &NotebookDatabase,
    app_version: &str,
    output_path: &Path,
) -> Result<(), String> {
    let available: HashMap<String, AttachmentRecord> = db
        .get_all_attachments()?
        .into_iter()
        .map(|attachment| (attachment.relative_path.clone(), attachment))
        .collect();

    let mut referenced: BTreeSet<String> = BTreeSet::new();
    for note in &data.notes {
        for relative_path in referenced_attachment_paths(&note.content) {
            referenced.insert(relative_path);
        }
    }

    let mut attachments: Vec<AttachmentRecord> = Vec::new();
    for relative_path in referenced {
        match available.get(&relative_path) {
            Some(record) => attachments.push(record.clone()),
            None => attachments.push(store.ensure_attachment_record(db, &relative_path)?),
        }
    }

    let backup = FreeNotesBackupV2 {
        format: "freenotes-backup".to_string(),
        format_version: 2,
        app_version: app_version.to_string(),
        exported_at: crate::now_ms(),
        data: data.clone(),
        attachments: attachments.clone(),
    };
    write_backup_zip(output_path, &backup, &attachments, store)
}

pub struct BackupInspection {
    pub data: NotebookData,
    pub attachments: Vec<AttachmentRecord>,
    pub temp_dir: PathBuf,
}

/// Normalize and validate an archive entry name like `safeEntryName`.
fn safe_entry_name(file_name: &str) -> Result<String, String> {
    let normalized = file_name.replace('\\', "/");
    if normalized.contains('\0')
        || normalized.starts_with('/')
        || normalized.split('/').any(|part| part == "..")
    {
        return Err("备份包含不安全的文件路径。".to_string());
    }
    if normalized != MANIFEST_NAME && !normalized.starts_with("attachments/") {
        return Err("备份包含不支持的文件。".to_string());
    }
    Ok(normalized)
}

fn extract_zip(zip_path: &Path, target_dir: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("无法读取备份包：{e}"))?;
    let root = std::path::absolute(target_dir).map_err(|e| e.to_string())?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| e.to_string())?;
        let raw_name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let name = safe_entry_name(&raw_name)?;
        if name.ends_with('/') || entry.is_dir() {
            std::fs::create_dir_all(target_dir.join(&name)).map_err(|e| e.to_string())?;
            continue;
        }
        let destination = target_dir.join(&name);
        let absolute_destination = std::path::absolute(&destination).map_err(|e| e.to_string())?;
        if !absolute_destination.starts_with(&root) {
            return Err("备份包含不安全的文件路径。".to_string());
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&destination).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Extract and validate a `.freenotes.zip` bundle into a fresh temp directory.
pub fn read_backup_bundle(zip_path: &Path, temp_base: &Path) -> Result<BackupInspection, String> {
    let temp_dir = temp_base.join(format!("freenotes-restore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;

    let result = (|| -> Result<BackupInspection, String> {
        extract_zip(zip_path, &temp_dir)?;

        let manifest_path = temp_dir.join(MANIFEST_NAME);
        let raw_text = std::fs::read_to_string(&manifest_path)
            .map_err(|_| "这不是受支持的 FreeNotes 备份包。".to_string())?;
        let raw: Value = serde_json::from_str(&raw_text)
            .map_err(|_| "这不是受支持的 FreeNotes 备份包。".to_string())?;
        let Some(obj) = raw.as_object() else {
            return Err("这不是受支持的 FreeNotes 备份包。".to_string());
        };
        if obj.get("format").and_then(Value::as_str) != Some("freenotes-backup")
            || obj.get("formatVersion").and_then(Value::as_i64) != Some(2)
        {
            return Err("这不是受支持的 FreeNotes 备份包。".to_string());
        }
        let data_value = obj.get("data").ok_or_else(|| "备份索引不完整或格式不正确。".to_string())?;
        let attachments_value = obj
            .get("attachments")
            .and_then(Value::as_array)
            .ok_or_else(|| "备份索引不完整或格式不正确。".to_string())?;
        if !is_notebook_data(data_value) || !attachments_value.iter().all(is_attachment_record) {
            return Err("备份索引不完整或格式不正确。".to_string());
        }
        let data = notebook_data_from_value(data_value)?;
        let attachments: Vec<AttachmentRecord> = serde_json::from_value(Value::Array(
            attachments_value.clone(),
        ))
        .map_err(|_| "备份索引不完整或格式不正确。".to_string())?;

        let available: BTreeSet<&str> = attachments
            .iter()
            .map(|attachment| attachment.relative_path.as_str())
            .collect();
        for note in &data.notes {
            for relative_path in referenced_attachment_paths(&note.content) {
                if !available.contains(relative_path.as_str()) {
                    return Err("备份缺少笔记引用的图片附件。".to_string());
                }
            }
        }

        let root = std::path::absolute(&temp_dir).map_err(|e| e.to_string())?;
        for record in &attachments {
            if record.id != record.sha256 {
                return Err("备份附件索引无效。".to_string());
            }
            let extracted_path = temp_dir.join(&record.relative_path);
            let absolute = std::path::absolute(&extracted_path).map_err(|e| e.to_string())?;
            if !absolute.starts_with(&root) || absolute == root {
                return Err("备份附件路径无效。".to_string());
            }
            let stat = std::fs::metadata(&absolute).map_err(|_| "备份附件大小校验失败。".to_string())?;
            if !stat.is_file() || stat.len() != record.byte_size as u64 {
                return Err("备份附件大小校验失败。".to_string());
            }
            let digest = sha256_file(&absolute).map_err(|_| "备份附件校验失败。".to_string())?;
            if digest != record.sha256 {
                return Err("备份附件校验失败。".to_string());
            }
        }

        Ok(BackupInspection {
            data,
            attachments,
            temp_dir: temp_dir.clone(),
        })
    })();

    match result {
        Ok(inspection) => Ok(inspection),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&temp_dir);
            Err(error)
        }
    }
}

/// Copy verified attachment files from the extracted bundle into the store.
pub fn import_backup_attachments(
    inspection: &BackupInspection,
    store: &AttachmentStore,
    db: &NotebookDatabase,
) -> Result<Vec<AttachmentRecord>, String> {
    let mut attachments = Vec::new();
    for record in &inspection.attachments {
        let extracted_path = inspection.temp_dir.join(&record.relative_path);
        let data = std::fs::read(&extracted_path).map_err(|e| e.to_string())?;
        let saved = store.save_buffer(db, &data, &record.file_name, &record.mime_type)?;
        if saved.relative_path != record.relative_path {
            return Err("备份附件索引与文件不匹配。".to_string());
        }
        attachments.push(saved);
    }
    Ok(attachments)
}

pub fn cleanup_backup_inspection(inspection: BackupInspection) {
    let _ = std::fs::remove_dir_all(&inspection.temp_dir);
}

/// True when a file name matches a daily snapshot (`notes-YYYY-MM-DD.db`).
pub fn is_daily_snapshot_name(name: &str) -> bool {
    RE_DAY_DB.is_match(name)
}

/// Verify a raw attachment digest (used by tests and helpers).
pub fn digest_bytes(data: &[u8]) -> String {
    sha256_bytes(data)
}
