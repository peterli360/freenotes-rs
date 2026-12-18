//! Notebook data normalization and factories (mirrors `src/renderer/lib/data.ts`).

use std::collections::HashSet;

use serde_json::Value;

use crate::model::{Folder, Note, NotebookData};
use crate::settings::{normalize_settings, DEFAULT_SETTINGS};

/// Create a folder with a fresh id. Blank names fall back to `新建文件夹`.
pub fn create_folder(name: &str, now: i64) -> Folder {
    let trimmed = name.trim();
    Folder {
        id: uuid::Uuid::new_v4().to_string(),
        name: if trimmed.is_empty() {
            "新建文件夹".to_string()
        } else {
            trimmed.to_string()
        },
        created_at: now,
    }
}

/// A minimal notebook with a single default folder.
pub fn create_empty_data(now: i64) -> NotebookData {
    NotebookData {
        version: 1,
        folders: vec![Folder {
            id: uuid::Uuid::new_v4().to_string(),
            name: "备忘录".to_string(),
            created_at: now,
        }],
        notes: Vec::new(),
        settings: DEFAULT_SETTINGS,
    }
}

/// Make notebook data safe to use, even if it was edited by hand.
/// Mirrors `normalizeData`: restores missing folders, re-homes orphan notes
/// and resets invalid settings.
pub fn normalize_data(raw: NotebookData, now: i64) -> NotebookData {
    let mut folders: Vec<Folder> = raw
        .folders
        .into_iter()
        .map(|folder| {
            let name = folder.name.trim();
            Folder {
                name: if name.is_empty() {
                    "未命名文件夹".to_string()
                } else {
                    name.to_string()
                },
                ..folder
            }
        })
        .collect();

    if folders.is_empty() {
        folders.push(Folder {
            id: uuid::Uuid::new_v4().to_string(),
            name: "备忘录".to_string(),
            created_at: now,
        });
    }

    let folder_ids: HashSet<&str> = folders.iter().map(|folder| folder.id.as_str()).collect();
    let fallback_folder_id = folders[0].id.clone();

    let notes: Vec<Note> = raw
        .notes
        .into_iter()
        .map(|mut note| {
            if note.id.is_empty() {
                note.id = uuid::Uuid::new_v4().to_string();
            }
            if !folder_ids.contains(note.folder_id.as_str()) {
                note.folder_id = fallback_folder_id.clone();
            }
            note
        })
        .collect();

    let settings = match serde_json::to_value(&raw.settings) {
        Ok(value) => normalize_settings(&value),
        Err(_) => normalize_settings(&Value::Null),
    };

    NotebookData {
        version: 1,
        folders,
        notes,
        settings,
    }
}
