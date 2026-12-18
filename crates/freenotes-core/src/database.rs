//! SQLite persistence mirroring `src/main/database.ts`.
//!
//! The schema (tables, indexes, `PRAGMA user_version = 3`, `meta` keys) is
//! byte-for-byte compatible with the original FreeNotes database, so either
//! application can open a database written by the other.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::model::{
    AttachmentRecord, Folder, Note, NotebookData, NotebookSettings, SaveResult,
};
use crate::settings::normalize_settings;

const SCHEMA_VERSION: i64 = 3;

const SCHEMA_SQL: &str = r#"
  CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
  ) STRICT;

  CREATE TABLE IF NOT EXISTS folders (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL
  ) STRICT;

  CREATE TABLE IF NOT EXISTS notes (
    id TEXT PRIMARY KEY,
    folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE RESTRICT,
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    text TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
  ) STRICT;

  CREATE TABLE IF NOT EXISTS settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    theme TEXT NOT NULL,
    sort_by TEXT NOT NULL,
    sort_dir TEXT NOT NULL,
    font_family TEXT NOT NULL DEFAULT 'system',
    font_size INTEGER NOT NULL DEFAULT 14
  ) STRICT;

  CREATE TABLE IF NOT EXISTS attachments (
    id TEXT PRIMARY KEY,
    relative_path TEXT NOT NULL UNIQUE,
    file_name TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    byte_size INTEGER NOT NULL,
    sha256 TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
  ) STRICT;

  CREATE INDEX IF NOT EXISTS idx_attachments_path
    ON attachments(relative_path);

  CREATE INDEX IF NOT EXISTS idx_notes_folder
    ON notes(folder_id);

  CREATE INDEX IF NOT EXISTS idx_notes_active_updated
    ON notes(updated_at DESC)
    WHERE deleted_at IS NULL;

  CREATE INDEX IF NOT EXISTS idx_notes_active_created
    ON notes(created_at DESC)
    WHERE deleted_at IS NULL;

  CREATE INDEX IF NOT EXISTS idx_notes_active_title
    ON notes(title)
    WHERE deleted_at IS NULL;

  CREATE INDEX IF NOT EXISTS idx_notes_deleted
    ON notes(deleted_at DESC)
    WHERE deleted_at IS NOT NULL;
"#;

const ATTACHMENTS_SCHEMA_SQL: &str = r#"
  CREATE TABLE IF NOT EXISTS attachments (
    id TEXT PRIMARY KEY,
    relative_path TEXT NOT NULL UNIQUE,
    file_name TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    byte_size INTEGER NOT NULL,
    sha256 TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
  ) STRICT;

  CREATE INDEX IF NOT EXISTS idx_attachments_path
    ON attachments(relative_path);
"#;

const FONT_SETTINGS_SCHEMA_SQL: &str = r#"
  ALTER TABLE settings ADD COLUMN font_family TEXT NOT NULL DEFAULT 'system';
  ALTER TABLE settings ADD COLUMN font_size INTEGER NOT NULL DEFAULT 14;
"#;

fn folder_changed(previous: Option<&Folder>, next: &Folder) -> bool {
    match previous {
        None => true,
        Some(prev) => prev.name != next.name || prev.created_at != next.created_at,
    }
}

fn note_changed(previous: Option<&Note>, next: &Note) -> bool {
    match previous {
        None => true,
        Some(prev) => {
            prev.folder_id != next.folder_id
                || prev.title != next.title
                || prev.content != next.content
                || prev.text != next.text
                || prev.pinned != next.pinned
                || prev.created_at != next.created_at
                || prev.updated_at != next.updated_at
                || prev.deleted_at != next.deleted_at
        }
    }
}

fn settings_changed(previous: Option<&NotebookSettings>, next: &NotebookSettings) -> bool {
    match previous {
        None => true,
        Some(prev) => prev != next,
    }
}

pub struct NotebookDatabase {
    conn: Option<Connection>,
    file_path: PathBuf,
    last_saved: Option<NotebookData>,
    closed: bool,
}

impl NotebookDatabase {
    /// Open (or create) the database at `file_path`, migrate the schema to
    /// v3 and load the current snapshot into memory for incremental saves.
    pub fn new(file_path: impl Into<PathBuf>) -> Result<Self, String> {
        let file_path = file_path.into();
        if let Some(parent) = file_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|_| "无法创建数据库目录。".to_string())?;
            }
        }
        let conn = Connection::open(&file_path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;\nPRAGMA synchronous = FULL;\nPRAGMA foreign_keys = ON;\nPRAGMA busy_timeout = 5000;",
        )
        .map_err(|e| e.to_string())?;

        let mut db = Self {
            conn: Some(conn),
            file_path,
            last_saved: None,
            closed: false,
        };
        db.ensure_schema()?;
        db.assert_integrity()?;
        db.last_saved = db.read_notebook()?;
        Ok(db)
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    fn conn(&self) -> Result<&Connection, String> {
        if self.closed {
            return Err("数据库已经关闭。".to_string());
        }
        self.conn
            .as_ref()
            .ok_or_else(|| "数据库已经关闭。".to_string())
    }

    fn ensure_schema(&self) -> Result<(), String> {
        let conn = self.conn()?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if version > SCHEMA_VERSION {
            return Err("数据库版本高于当前 FreeNotes 支持的版本。".to_string());
        }
        if version == SCHEMA_VERSION {
            return Ok(());
        }

        conn.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
        let migrate = || -> Result<(), String> {
            if version == 0 {
                conn.execute_batch(SCHEMA_SQL).map_err(|e| e.to_string())?;
                self.set_meta("attachments_migrated", "1")?;
            } else {
                if version < 2 {
                    conn.execute_batch(ATTACHMENTS_SCHEMA_SQL).map_err(|e| e.to_string())?;
                    self.set_meta("attachments_migrated", "0")?;
                }
                if version < 3 {
                    conn.execute_batch(FONT_SETTINGS_SCHEMA_SQL).map_err(|e| e.to_string())?;
                }
            }
            conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
                .map_err(|e| e.to_string())?;
            conn.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
            Ok(())
        };
        if let Err(error) = migrate() {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(error);
        }
        Ok(())
    }

    fn assert_integrity(&self) -> Result<(), String> {
        let conn = self.conn()?;
        let result: String = conn
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if result != "ok" {
            return Err("数据库完整性检查失败，已停止加载以避免覆盖现有数据。".to_string());
        }
        Ok(())
    }

    fn get_meta(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.conn()?;
        conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |row| row.get(0))
            .optional()
            .map_err(|e| e.to_string())
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn is_initialized(&self) -> bool {
        self.get_meta("initialized").ok().flatten().as_deref() == Some("1")
    }

    pub fn needs_attachment_migration(&self) -> bool {
        self.get_meta("attachments_migrated").ok().flatten().as_deref() != Some("1")
    }

    pub fn mark_attachment_migration_complete(&self) -> Result<(), String> {
        self.set_meta("attachments_migrated", "1")
    }

    fn map_attachment_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AttachmentRecord> {
        Ok(AttachmentRecord {
            id: row.get(0)?,
            relative_path: row.get(1)?,
            file_name: row.get(2)?,
            mime_type: row.get(3)?,
            byte_size: row.get(4)?,
            sha256: row.get(5)?,
            created_at: row.get(6)?,
        })
    }

    pub fn get_all_attachments(&self) -> Result<Vec<AttachmentRecord>, String> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, relative_path, file_name, mime_type, byte_size, sha256, created_at FROM attachments ORDER BY created_at ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], Self::map_attachment_row)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn save_attachments(&self, attachments: &[AttachmentRecord]) -> Result<(), String> {
        if attachments.is_empty() {
            return Ok(());
        }
        let conn = self.conn()?;
        conn.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
        let result = (|| -> Result<(), String> {
            let mut stmt = conn
                .prepare(
                    "INSERT INTO attachments(id, relative_path, file_name, mime_type, byte_size, sha256, created_at)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(id) DO UPDATE SET
                       relative_path = excluded.relative_path,
                       file_name = excluded.file_name,
                       mime_type = excluded.mime_type,
                       byte_size = excluded.byte_size,
                       sha256 = excluded.sha256,
                       created_at = excluded.created_at",
                )
                .map_err(|e| e.to_string())?;
            for attachment in attachments {
                stmt.execute(params![
                    attachment.id,
                    attachment.relative_path,
                    attachment.file_name,
                    attachment.mime_type,
                    attachment.byte_size,
                    attachment.sha256,
                    attachment.created_at,
                ])
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
                Ok(())
            }
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(error)
            }
        }
    }

    /// Create a consistent copy of the database using `VACUUM INTO`.
    pub fn create_snapshot(&self, target_path: &Path) -> Result<(), String> {
        if self.closed {
            return Err("数据库已经关闭。".to_string());
        }
        let conn = self.conn()?;
        if let Some(parent) = target_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let millis = crate::now_ms();
        let temp_path = format!(
            "{}.{}.{}.tmp",
            target_path.display(),
            std::process::id(),
            millis
        );
        let _ = std::fs::remove_file(&temp_path);
        let escaped = temp_path.replace('\'', "''");
        let snapshot = || -> Result<(), String> {
            conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))
                .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(target_path);
            std::fs::rename(&temp_path, target_path).map_err(|e| e.to_string())?;
            Ok(())
        };
        if let Err(error) = snapshot() {
            let _ = std::fs::remove_file(&temp_path);
            return Err(error);
        }
        Ok(())
    }

    fn read_notebook(&self) -> Result<Option<NotebookData>, String> {
        if !self.is_initialized() {
            return Ok(None);
        }
        let conn = self.conn()?;

        let folders = {
            let mut stmt = conn
                .prepare("SELECT id, name, created_at FROM folders ORDER BY created_at ASC, id ASC")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(Folder {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        created_at: row.get(2)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            out
        };

        let notes = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, folder_id, title, content, text, pinned, created_at, updated_at, deleted_at FROM notes ORDER BY created_at ASC, id ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(Note {
                        id: row.get(0)?,
                        folder_id: row.get(1)?,
                        title: row.get(2)?,
                        content: row.get(3)?,
                        text: row.get(4)?,
                        pinned: row.get::<_, i64>(5)? != 0,
                        created_at: row.get(6)?,
                        updated_at: row.get(7)?,
                        deleted_at: row.get(8)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            out
        };

        let settings_row: Option<(String, String, String, String, i64)> = conn
            .query_row(
                "SELECT theme, sort_by, sort_dir, font_family, font_size FROM settings WHERE id = 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let settings = match settings_row {
            Some((theme, sort_by, sort_dir, font_family, font_size)) => normalize_settings(&json!({
                "theme": theme,
                "sortBy": sort_by,
                "sortDir": sort_dir,
                "fontFamily": font_family,
                "fontSize": font_size,
            })),
            None => NotebookSettings::default(),
        };

        Ok(Some(NotebookData {
            version: 1,
            folders,
            notes,
            settings,
        }))
    }

    /// Load the full notebook, or `None` before the first write.
    pub fn load(&self) -> Result<Option<NotebookData>, String> {
        self.read_notebook()
    }

    /// Alias of `load` kept for parity with the original API.
    pub fn snapshot(&self) -> Result<Option<NotebookData>, String> {
        self.read_notebook()
    }

    fn normalize_data(input: NotebookData) -> NotebookData {
        let settings = normalize_settings(
            &serde_json::to_value(&input.settings).unwrap_or(Value::Null),
        );
        NotebookData { settings, ..input }
    }

    /// Persist a full notebook snapshot using row-level incremental updates
    /// inside one immediate transaction.
    pub fn save(&mut self, input: NotebookData) -> SaveResult {
        if self.closed {
            return SaveResult::err("数据库已经关闭。");
        }
        let data = Self::normalize_data(input);
        let saved_at = crate::now_ms();

        let previous_folders: HashMap<String, Folder> = self
            .last_saved
            .as_ref()
            .map(|prev| {
                prev.folders
                    .iter()
                    .map(|folder| (folder.id.clone(), folder.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let previous_notes: HashMap<String, Note> = self
            .last_saved
            .as_ref()
            .map(|prev| {
                prev.notes
                    .iter()
                    .map(|note| (note.id.clone(), note.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let incoming_folder_ids: HashSet<&str> =
            data.folders.iter().map(|folder| folder.id.as_str()).collect();
        let incoming_note_ids: HashSet<&str> =
            data.notes.iter().map(|note| note.id.as_str()).collect();

        let result: Result<(), String> = (|| {
            let conn = self.conn()?;
            conn.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
            let tx = (|| -> Result<(), String> {
                {
                    let mut upsert_folder = conn
                        .prepare(
                            "INSERT INTO folders(id, name, created_at) VALUES(?1, ?2, ?3)
                             ON CONFLICT(id) DO UPDATE SET name = excluded.name, created_at = excluded.created_at",
                        )
                        .map_err(|e| e.to_string())?;
                    for folder in &data.folders {
                        if folder_changed(previous_folders.get(&folder.id), folder) {
                            upsert_folder
                                .execute(params![folder.id, folder.name, folder.created_at])
                                .map_err(|e| e.to_string())?;
                        }
                    }
                }
                {
                    let mut upsert_note = conn
                        .prepare(
                            "INSERT INTO notes(id, folder_id, title, content, text, pinned, created_at, updated_at, deleted_at)
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                             ON CONFLICT(id) DO UPDATE SET
                               folder_id = excluded.folder_id,
                               title = excluded.title,
                               content = excluded.content,
                               text = excluded.text,
                               pinned = excluded.pinned,
                               created_at = excluded.created_at,
                               updated_at = excluded.updated_at,
                               deleted_at = excluded.deleted_at",
                        )
                        .map_err(|e| e.to_string())?;
                    for note in &data.notes {
                        if note_changed(previous_notes.get(&note.id), note) {
                            upsert_note
                                .execute(params![
                                    note.id,
                                    note.folder_id,
                                    note.title,
                                    note.content,
                                    note.text,
                                    if note.pinned { 1 } else { 0 },
                                    note.created_at,
                                    note.updated_at,
                                    note.deleted_at,
                                ])
                                .map_err(|e| e.to_string())?;
                        }
                    }
                }
                for id in previous_notes.keys() {
                    if !incoming_note_ids.contains(id.as_str()) {
                        conn.execute("DELETE FROM notes WHERE id = ?1", params![id])
                            .map_err(|e| e.to_string())?;
                    }
                }
                for id in previous_folders.keys() {
                    if !incoming_folder_ids.contains(id.as_str()) {
                        conn.execute("DELETE FROM folders WHERE id = ?1", params![id])
                            .map_err(|e| e.to_string())?;
                    }
                }
                if settings_changed(self.last_saved.as_ref().map(|prev| &prev.settings), &data.settings) {
                    conn.execute(
                        "INSERT INTO settings(id, theme, sort_by, sort_dir, font_family, font_size)
                         VALUES(1, ?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT(id) DO UPDATE SET
                           theme = excluded.theme,
                           sort_by = excluded.sort_by,
                           sort_dir = excluded.sort_dir,
                           font_family = excluded.font_family,
                           font_size = excluded.font_size",
                        params![
                            data.settings.theme.as_str(),
                            data.settings.sort_by.as_str(),
                            data.settings.sort_dir.as_str(),
                            data.settings.font_family.as_str(),
                            data.settings.font_size,
                        ],
                    )
                    .map_err(|e| e.to_string())?;
                }
                self.set_meta("notebook_version", "1")?;
                self.set_meta("initialized", "1")?;
                self.set_meta("last_saved_at", &saved_at.to_string())?;
                Ok(())
            })();
            match tx {
                Ok(()) => {
                    conn.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
                    Ok(())
                }
                Err(error) => {
                    let _ = conn.execute_batch("ROLLBACK;");
                    Err(error)
                }
            }
        })();

        match result {
            Ok(()) => {
                self.last_saved = Some(data);
                SaveResult::ok(saved_at)
            }
            Err(error) => {
                eprintln!("[freenotes-rs] SQLite save failed: {error}");
                SaveResult::err("写入本地数据库失败。")
            }
        }
    }

    /// Replace the entire database contents in one transaction (used by
    /// restore and legacy JSON import).
    pub fn replace(&mut self, input: NotebookData, attachments: &[AttachmentRecord]) -> SaveResult {
        if self.closed {
            return SaveResult::err("数据库已经关闭。");
        }
        let data = Self::normalize_data(input);
        let saved_at = crate::now_ms();

        let result: Result<(), String> = (|| {
            let conn = self.conn()?;
            conn.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
            let tx = (|| -> Result<(), String> {
                conn.execute_batch("DELETE FROM notes;").map_err(|e| e.to_string())?;
                conn.execute_batch("DELETE FROM folders;").map_err(|e| e.to_string())?;
                conn.execute_batch("DELETE FROM attachments;").map_err(|e| e.to_string())?;
                {
                    let mut insert_folder = conn
                        .prepare("INSERT INTO folders(id, name, created_at) VALUES(?1, ?2, ?3)")
                        .map_err(|e| e.to_string())?;
                    for folder in &data.folders {
                        insert_folder
                            .execute(params![folder.id, folder.name, folder.created_at])
                            .map_err(|e| e.to_string())?;
                    }
                }
                {
                    let mut insert_note = conn
                        .prepare(
                            "INSERT INTO notes(id, folder_id, title, content, text, pinned, created_at, updated_at, deleted_at)
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        )
                        .map_err(|e| e.to_string())?;
                    for note in &data.notes {
                        insert_note
                            .execute(params![
                                note.id,
                                note.folder_id,
                                note.title,
                                note.content,
                                note.text,
                                if note.pinned { 1 } else { 0 },
                                note.created_at,
                                note.updated_at,
                                note.deleted_at,
                            ])
                            .map_err(|e| e.to_string())?;
                    }
                }
                {
                    let mut insert_attachment = conn
                        .prepare(
                            "INSERT INTO attachments(id, relative_path, file_name, mime_type, byte_size, sha256, created_at)
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        )
                        .map_err(|e| e.to_string())?;
                    for attachment in attachments {
                        insert_attachment
                            .execute(params![
                                attachment.id,
                                attachment.relative_path,
                                attachment.file_name,
                                attachment.mime_type,
                                attachment.byte_size,
                                attachment.sha256,
                                attachment.created_at,
                            ])
                            .map_err(|e| e.to_string())?;
                    }
                }
                conn.execute(
                    "INSERT INTO settings(id, theme, sort_by, sort_dir, font_family, font_size)
                     VALUES(1, ?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(id) DO UPDATE SET
                       theme = excluded.theme,
                       sort_by = excluded.sort_by,
                       sort_dir = excluded.sort_dir,
                       font_family = excluded.font_family,
                       font_size = excluded.font_size",
                    params![
                        data.settings.theme.as_str(),
                        data.settings.sort_by.as_str(),
                        data.settings.sort_dir.as_str(),
                        data.settings.font_family.as_str(),
                        data.settings.font_size,
                    ],
                )
                .map_err(|e| e.to_string())?;
                self.set_meta("notebook_version", "1")?;
                self.set_meta("initialized", "1")?;
                self.set_meta("attachments_migrated", "1")?;
                self.set_meta("last_saved_at", &saved_at.to_string())?;
                Ok(())
            })();
            match tx {
                Ok(()) => {
                    conn.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
                    Ok(())
                }
                Err(error) => {
                    let _ = conn.execute_batch("ROLLBACK;");
                    Err(error)
                }
            }
        })();

        match result {
            Ok(()) => {
                self.last_saved = Some(data);
                SaveResult::ok(saved_at)
            }
            Err(error) => {
                eprintln!("[freenotes-rs] SQLite replace failed: {error}");
                SaveResult::err("恢复数据到本地数据库失败。")
            }
        }
    }

    /// Checkpoint the WAL and close the connection.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        if let Some(conn) = self.conn.take() {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            let _ = conn.close();
        }
    }
}

impl Drop for NotebookDatabase {
    fn drop(&mut self) {
        self.close();
    }
}
