//! Image attachment storage mirroring `src/main/attachments.ts`.
//!
//! Files live under `<data dir>/attachments/<sha prefix two chars>/<sha256>.<ext>`.
//! Notes reference them through the canonical `freenotes-asset:///attachments/...`
//! URL, exactly like the original Electron build, so databases stay portable
//! between both applications.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine;
use regex::Regex;
use sha2::{Digest, Sha256};

use crate::database::NotebookDatabase;
use crate::model::{AttachmentRecord, NotebookData};

pub const ATTACHMENT_SCHEME: &str = "freenotes-asset";

static DATA_URL_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"data:(image/[a-zA-Z0-9.+-]+);base64,([a-zA-Z0-9+/=\r\n]+)").unwrap()
});
static ASSET_URL_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"freenotes-asset://([^"'\s<>]+)"#).unwrap());

fn mime_for_extension(extension: &str) -> &'static str {
    match extension {
        "avif" => "image/avif",
        "gif" => "image/gif",
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

fn extension_for_mime_type(mime_type: &str) -> Option<&'static str> {
    match mime_type {
        "image/avif" => Some("avif"),
        "image/gif" => Some("gif"),
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/svg+xml" => Some("svg"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

pub fn mime_type_for_path(file_path: &Path) -> &'static str {
    let extension = file_path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_lowercase())
        .unwrap_or_default();
    mime_for_extension(&extension)
}

fn extension_for_mime(mime_type: &str, file_name: &str) -> String {
    if let Some(ext) = extension_for_mime_type(mime_type) {
        return ext.to_string();
    }
    Path::new(file_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_lowercase())
        .filter(|ext| !ext.is_empty())
        .unwrap_or_else(|| "bin".to_string())
}

/// Percent-encode one path segment the way JS `encodeURIComponent` does.
pub fn encode_uri_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        let ch = *byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Decode `%XX` escapes; invalid UTF-8 is replaced like `decodeURIComponent`
/// fallbacks in the original (which simply skip malformed URLs).
pub fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let high = (bytes[i + 1] as char).to_digit(16)?;
            let low = (bytes[i + 2] as char).to_digit(16)?;
            out.push((high * 16 + low) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Canonical URL stored inside note HTML.
pub fn asset_url_for(relative_path: &str) -> String {
    let encoded = relative_path
        .split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/");
    format!("{ATTACHMENT_SCHEME}:///{encoded}")
}

/// Attachment paths referenced by `freenotes-asset://` URLs in note HTML.
pub fn referenced_attachment_paths(html: &str) -> std::collections::BTreeSet<String> {
    let mut paths = std::collections::BTreeSet::new();
    for captures in ASSET_URL_PATTERN.captures_iter(html) {
        let Some(raw) = captures.get(1) else { continue };
        let Some(decoded) = percent_decode(raw.as_str()) else { continue };
        let relative_path = decoded.trim_start_matches('/');
        if relative_path.starts_with("attachments/") {
            paths.insert(relative_path.to_string());
        }
    }
    paths
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    hex::encode(digest)
}

fn decode_base64_lenient(input: &str) -> Option<Vec<u8>> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&cleaned) {
        return Some(bytes);
    }
    let unpadded = cleaned.trim_end_matches('=');
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(unpadded)
        .ok()
}

/// Normalize a POSIX-style relative path (`a/./b` -> `a/b`); returns `None`
/// if the path tries to escape with `..`.
fn normalize_posix_path(input: &str) -> Option<String> {
    let replaced = input.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in replaced.split('/') {
        match part {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn sanitize_file_name(file_name: &str, extension: &str) -> String {
    let cleaned: String = file_name
        .chars()
        .map(|ch| {
            if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (ch as u32) < 0x20 {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        format!("image.{extension}")
    } else {
        trimmed.to_string()
    }
}

fn write_buffer_atomically(target_path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = target_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut temp_os = target_path.as_os_str().to_os_string();
    temp_os.push(format!(".{}.{}.tmp", std::process::id(), uuid::Uuid::new_v4()));
    let temp_path = PathBuf::from(temp_os);
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&temp_path).map_err(|e| e.to_string())?;
        file.write_all(data).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        match std::fs::rename(&temp_path, target_path) {
            Ok(()) => Ok(()),
            Err(rename_error) => {
                if !target_path.exists() {
                    return Err(rename_error.to_string());
                }
                let _ = std::fs::remove_file(target_path);
                std::fs::rename(&temp_path, target_path).map_err(|e| e.to_string())
            }
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    result
}

pub struct AttachmentStore {
    user_data_dir: PathBuf,
    attachments_dir: PathBuf,
}

impl AttachmentStore {
    pub fn new(user_data_dir: impl Into<PathBuf>) -> Result<Self, String> {
        let user_data_dir = user_data_dir.into();
        let attachments_dir = user_data_dir.join("attachments");
        std::fs::create_dir_all(&attachments_dir).map_err(|e| e.to_string())?;
        Ok(Self {
            user_data_dir,
            attachments_dir,
        })
    }

    pub fn user_data_dir(&self) -> &Path {
        &self.user_data_dir
    }

    pub fn attachments_dir(&self) -> &Path {
        &self.attachments_dir
    }

    /// Resolve an `attachments/...` relative path inside the data directory.
    pub fn resolve_relative_path(&self, relative_path: &str) -> Result<PathBuf, String> {
        let normalized = normalize_posix_path(relative_path)
            .ok_or_else(|| "附件路径无效。".to_string())?;
        if !normalized.starts_with("attachments/") {
            return Err("附件路径无效。".to_string());
        }
        let mut resolved = self.user_data_dir.clone();
        for part in normalized.split('/') {
            resolved.push(part);
        }
        if !resolved.starts_with(&self.attachments_dir) {
            return Err("附件路径超出允许范围。".to_string());
        }
        Ok(resolved)
    }

    pub fn list_attachments(&self, db: &NotebookDatabase) -> Result<Vec<AttachmentRecord>, String> {
        db.get_all_attachments()
    }

    /// Make sure an attachment record exists for a file already on disk.
    pub fn ensure_attachment_record(
        &self,
        db: &NotebookDatabase,
        relative_path: &str,
    ) -> Result<AttachmentRecord, String> {
        let existing = db
            .get_all_attachments()?
            .into_iter()
            .find(|attachment| attachment.relative_path == relative_path);
        if let Some(record) = existing {
            return Ok(record);
        }
        let file_path = self.resolve_relative_path(relative_path)?;
        let data = std::fs::read(&file_path).map_err(|e| e.to_string())?;
        let sha256 = sha256_hex(&data);
        let attachment = AttachmentRecord {
            id: sha256.clone(),
            relative_path: relative_path.to_string(),
            file_name: file_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            mime_type: mime_type_for_path(&file_path).to_string(),
            byte_size: data.len() as i64,
            sha256,
            created_at: crate::now_ms(),
        };
        db.save_attachments(std::slice::from_ref(&attachment))?;
        Ok(attachment)
    }

    /// Store image bytes content-addressed by SHA-256.
    pub fn save_buffer(
        &self,
        db: &NotebookDatabase,
        data: &[u8],
        file_name: &str,
        mime_type: &str,
    ) -> Result<AttachmentRecord, String> {
        if !mime_type.starts_with("image/") {
            return Err("只支持图片附件。".to_string());
        }
        if data.is_empty() {
            return Err("附件内容为空。".to_string());
        }

        let sha256 = sha256_hex(data);
        let extension = extension_for_mime(mime_type, file_name);
        let relative_path = format!("attachments/{}/{}.{}", &sha256[..2], sha256, extension);
        let target_path = self.resolve_relative_path(&relative_path)?;

        let mut should_write = true;
        if target_path.exists() {
            if let Ok(existing) = std::fs::read(&target_path) {
                should_write = sha256_hex(&existing) != sha256;
            }
        }
        if should_write {
            write_buffer_atomically(&target_path, data)?;
        }

        let attachment = AttachmentRecord {
            id: sha256.clone(),
            relative_path,
            file_name: sanitize_file_name(file_name, &extension),
            mime_type: mime_type.to_string(),
            byte_size: data.len() as i64,
            sha256,
            created_at: crate::now_ms(),
        };
        db.save_attachments(std::slice::from_ref(&attachment))?;
        Ok(attachment)
    }

    /// Extract `data:image/...;base64,...` payloads into attachment files and
    /// rewrite the HTML to use `freenotes-asset:///` URLs.
    pub fn migrate_inline_images(
        &self,
        db: &NotebookDatabase,
        html: &str,
    ) -> (String, Vec<AttachmentRecord>) {
        let mut replacements: Vec<(String, String)> = Vec::new();
        let mut attachments: Vec<AttachmentRecord> = Vec::new();

        for captures in DATA_URL_PATTERN.captures_iter(html) {
            let full = captures.get(0).map(|m| m.as_str().to_string()).unwrap_or_default();
            if full.is_empty() || replacements.iter().any(|(from, _)| *from == full) {
                continue;
            }
            let mime_type = captures.get(1).map(|m| m.as_str()).unwrap_or("image/png");
            let payload = captures.get(2).map(|m| m.as_str()).unwrap_or("");
            let Some(bytes) = decode_base64_lenient(payload) else {
                eprintln!("[freenotes-rs] Skipped invalid inline image during migration: bad base64");
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            let extension = extension_for_mime(mime_type, "");
            let file_name = format!("image.{extension}");
            match self.save_buffer(db, &bytes, &file_name, mime_type) {
                Ok(attachment) => {
                    replacements.push((full, asset_url_for(&attachment.relative_path)));
                    attachments.push(attachment);
                }
                Err(error) => {
                    eprintln!("[freenotes-rs] Skipped invalid inline image during migration: {error}");
                }
            }
        }

        let mut migrated = html.to_string();
        for (data_url, asset_url) in &replacements {
            migrated = migrated.replace(data_url, asset_url);
        }
        (migrated, attachments)
    }

    /// Replace every `freenotes-asset:///` URL with an inline base64 data URL
    /// so exported HTML/PDF files are self-contained.
    pub fn inline_assets(&self, html: &str) -> Result<String, String> {
        let mut replacements: Vec<(String, String)> = Vec::new();
        for captures in ASSET_URL_PATTERN.captures_iter(html) {
            let Some(full) = captures.get(0).map(|m| m.as_str().to_string()) else { continue };
            if replacements.iter().any(|(from, _)| *from == full) {
                continue;
            }
            let raw = captures.get(1).map(|m| m.as_str()).unwrap_or("");
            let decoded = percent_decode(raw).ok_or_else(|| "附件路径无效。".to_string())?;
            let relative_path = decoded.trim_start_matches('/');
            let file_path = self.resolve_relative_path(relative_path)?;
            let data = std::fs::read(&file_path).map_err(|e| e.to_string())?;
            let mime_type = mime_type_for_path(&file_path);
            let data_url = format!(
                "data:{mime_type};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&data)
            );
            replacements.push((full, data_url));
        }

        let mut inlined = html.to_string();
        for (asset_url, data_url) in &replacements {
            inlined = inlined.replace(asset_url, data_url);
        }
        Ok(inlined)
    }
}

/// Migrate inline base64 images for every note in a notebook snapshot.
pub fn migrate_notebook_inline_images(
    data: &NotebookData,
    store: &AttachmentStore,
    db: &NotebookDatabase,
) -> (NotebookData, Vec<AttachmentRecord>) {
    let mut attachment_map: Vec<AttachmentRecord> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut notes = Vec::with_capacity(data.notes.len());

    for note in &data.notes {
        let (html, attachments) = store.migrate_inline_images(db, &note.content);
        for attachment in attachments {
            if seen.insert(attachment.relative_path.clone()) {
                attachment_map.push(attachment);
            }
        }
        notes.push(crate::model::Note {
            content: html,
            ..note.clone()
        });
    }

    (
        NotebookData {
            notes,
            ..data.clone()
        },
        attachment_map,
    )
}
