//! Data model mirroring `src/shared/types.ts` from the original project.
//!
//! All JSON field names are camelCase so the Rust core reads and writes the
//! exact same `notes.db` rows, `notes-data.json` files and backup manifests as
//! the original TypeScript application.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SortKey {
    UpdatedAt,
    CreatedAt,
    Title,
}

impl SortKey {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UpdatedAt => "updatedAt",
            Self::CreatedAt => "createdAt",
            Self::Title => "title",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "updatedAt" => Some(Self::UpdatedAt),
            "createdAt" => Some(Self::CreatedAt),
            "title" => Some(Self::Title),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "asc" => Some(Self::Asc),
            "desc" => Some(Self::Desc),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FontFamily {
    System,
    Serif,
    Mono,
}

impl FontFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Serif => "serif",
            Self::Mono => "mono",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "serif" => Some(Self::Serif),
            "mono" => Some(Self::Mono),
            _ => None,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotebookSettings {
    pub theme: ThemePreference,
    pub sort_by: SortKey,
    pub sort_dir: SortDirection,
    pub font_family: FontFamily,
    pub font_size: i64,
}

impl Default for NotebookSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            sort_by: SortKey::UpdatedAt,
            sort_dir: SortDirection::Desc,
            font_family: FontFamily::System,
            font_size: 14,
        }
    }
}

/// Lenient deserialization mirroring `normalizeSettings` in the original app:
/// missing or unknown values fall back to the defaults instead of failing.
impl<'de> Deserialize<'de> for NotebookSettings {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(crate::settings::normalize_settings(&value))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub created_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub folder_id: String,
    pub title: String,
    /// Rich-text HTML produced by the editor.
    pub content: String,
    /// Plain text used for snippets and full-text search.
    pub text: String,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// `None` means the note is not in the trash.
    pub deleted_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotebookData {
    pub version: i64,
    pub folders: Vec<Folder>,
    pub notes: Vec<Note>,
    pub settings: NotebookSettings,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRecord {
    pub id: String,
    pub relative_path: String,
    pub file_name: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub sha256: String,
    pub created_at: i64,
}

/// V1 backup envelope (legacy `.freenotes.json` files).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FreeNotesBackup {
    pub format: String,
    pub format_version: i64,
    pub app_version: String,
    pub exported_at: i64,
    pub data: NotebookData,
}

/// V2 manifest stored inside `.freenotes.zip` bundles.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FreeNotesBackupV2 {
    pub format: String,
    pub format_version: i64,
    pub app_version: String,
    pub exported_at: i64,
    pub data: NotebookData,
    pub attachments: Vec<AttachmentRecord>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SaveResult {
    pub fn ok(saved_at: i64) -> Self {
        Self {
            ok: true,
            saved_at: Some(saved_at),
            error: None,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            saved_at: None,
            error: Some(message.into()),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileExportResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canceled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl FileExportResult {
    pub fn ok(file_path: impl Into<String>) -> Self {
        Self {
            ok: true,
            canceled: None,
            file_path: Some(file_path.into()),
            error: None,
        }
    }

    pub fn canceled() -> Self {
        Self {
            ok: false,
            canceled: Some(true),
            file_path: None,
            error: None,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            canceled: None,
            file_path: None,
            error: Some(message.into()),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canceled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<NotebookData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RestoreResult {
    pub fn ok(data: NotebookData) -> Self {
        Self {
            ok: true,
            canceled: None,
            data: Some(data),
            error: None,
        }
    }

    pub fn canceled() -> Self {
        Self {
            ok: false,
            canceled: Some(true),
            data: None,
            error: None,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            canceled: None,
            data: None,
            error: Some(message.into()),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SaveAttachmentResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment: Option<AttachmentRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SaveAttachmentResult {
    pub fn ok(attachment: AttachmentRecord, url: String) -> Self {
        Self {
            ok: true,
            attachment: Some(attachment),
            url: Some(url),
            error: None,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            attachment: None,
            url: None,
            error: Some(message.into()),
        }
    }
}

/// Search result returned to the UI. Mirrors `SearchResult` from `search.ts`
/// with the full note replaced by its id (the UI already holds the notes).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultDto {
    pub note_id: String,
    pub score: i64,
    pub matched_title: bool,
    pub snippet: String,
}

/// Payload returned by the `search` command.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub tokens: Vec<String>,
    pub results: Vec<SearchResultDto>,
}
