//! FreeNotes RS core library.
//!
//! This crate is a Rust port of the domain logic from the original
//! [FreeNotes](https://github.com/dzb/freenotes) Electron application:
//! SQLite persistence (schema v3, compatible with original `notes.db` files),
//! full-text search, image attachments, ZIP backup bundles, legacy MacNotes
//! migration, data normalization and standalone note export.
//!
//! The desktop shell (`freenotes-app`) only wires these pieces to a window,
//! file dialogs and Tauri commands.

pub mod attachments;
pub mod backup;
pub mod backup_bundle;
pub mod data;
pub mod database;
pub mod files;
pub mod format;
pub mod migrate;
pub mod model;
pub mod note;
pub mod note_export;
pub mod search;
pub mod seed;
pub mod settings;

pub use model::*;
pub use settings::{normalize_settings, DEFAULT_SETTINGS};

/// Shared error type for operations that cross module boundaries.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// Current UTC time in milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
