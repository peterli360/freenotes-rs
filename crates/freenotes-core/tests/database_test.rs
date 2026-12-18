use std::fs;
use std::path::Path;

use freenotes_core::database::NotebookDatabase;
use freenotes_core::model::{
    AttachmentRecord, Folder, Note, NotebookData, NotebookSettings, SortDirection, SortKey,
    ThemePreference, FontFamily,
};
use rusqlite::Connection;

fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("create temp dir")
}

fn open(path: &Path) -> NotebookDatabase {
    NotebookDatabase::new(path).expect("open database")
}

fn sample_data() -> NotebookData {
    NotebookData {
        version: 1,
        folders: vec![
            Folder {
                id: "folder-1".into(),
                name: "备忘录".into(),
                created_at: 1,
            },
            Folder {
                id: "folder-2".into(),
                name: "工作".into(),
                created_at: 2,
            },
        ],
        notes: vec![
            Note {
                id: "note-1".into(),
                folder_id: "folder-1".into(),
                title: "第一篇".into(),
                content: "<p>正文 <strong>一</strong></p><img src=\"data:image/png;base64,AAAA\" />".into(),
                text: "正文 一".into(),
                pinned: true,
                created_at: 10,
                updated_at: 20,
                deleted_at: None,
            },
            Note {
                id: "note-2".into(),
                folder_id: "folder-2".into(),
                title: "第二篇".into(),
                content: "<p>正文二</p>".into(),
                text: "正文二".into(),
                pinned: false,
                created_at: 11,
                updated_at: 21,
                deleted_at: Some(30),
            },
        ],
        settings: NotebookSettings {
            theme: ThemePreference::Dark,
            sort_by: SortKey::CreatedAt,
            sort_dir: SortDirection::Asc,
            font_family: FontFamily::Serif,
            font_size: 16,
        },
    }
}

#[test]
fn returns_none_before_the_first_write() {
    let dir = temp_dir();
    let db = open(&dir.path().join("notes.db"));
    assert!(db.load().unwrap().is_none());
}

#[test]
fn persists_a_complete_snapshot_and_reopens_it() {
    let dir = temp_dir();
    let path = dir.path().join("notes.db");
    let mut db = open(&path);
    let data = sample_data();
    assert!(db.save(data.clone()).ok);
    assert_eq!(db.load().unwrap(), Some(data.clone()));

    db.close();
    let reopened = open(&path);
    assert_eq!(reopened.load().unwrap(), Some(data.clone()));
    assert_eq!(reopened.snapshot().unwrap(), Some(data));
}

#[test]
fn applies_incremental_updates_pin_changes_moves_and_deletions() {
    let dir = temp_dir();
    let mut db = open(&dir.path().join("notes.db"));
    let initial = sample_data();
    db.save(initial.clone());

    let changed = NotebookData {
        version: 1,
        folders: vec![initial.folders[0].clone()],
        notes: vec![Note {
            folder_id: "folder-1".into(),
            title: "修改后的标题".into(),
            updated_at: 99,
            pinned: false,
            ..initial.notes[0].clone()
        }],
        settings: NotebookSettings {
            theme: ThemePreference::Light,
            sort_by: SortKey::Title,
            sort_dir: SortDirection::Desc,
            font_family: FontFamily::Mono,
            font_size: 13,
        },
    };

    let result = db.save(changed.clone());
    assert!(result.ok, "{:?}", result.error);
    assert_eq!(db.load().unwrap(), Some(changed));
}

#[test]
fn replaces_the_complete_database_in_one_operation() {
    let dir = temp_dir();
    let mut db = open(&dir.path().join("notes.db"));
    db.save(sample_data());

    let replacement = NotebookData {
        version: 1,
        folders: vec![Folder {
            id: "restored-folder".into(),
            name: "恢复文件夹".into(),
            created_at: 100,
        }],
        notes: vec![Note {
            id: "restored-note".into(),
            folder_id: "restored-folder".into(),
            title: "恢复后的备忘录".into(),
            content: "<p>来自备份</p>".into(),
            text: "来自备份".into(),
            pinned: false,
            created_at: 100,
            updated_at: 101,
            deleted_at: None,
        }],
        settings: NotebookSettings::default(),
    };

    assert!(db.replace(replacement.clone(), &[]).ok);
    assert_eq!(db.load().unwrap(), Some(replacement));
}

#[test]
fn preserves_large_embedded_image_payloads_exactly() {
    let dir = temp_dir();
    let mut db = open(&dir.path().join("notes.db"));
    let payload = "A".repeat(1024 * 1024);
    let mut data = sample_data();
    data.notes[0].content = format!("<p>图片</p><img src=\"data:image/png;base64,{payload}\" />");
    assert!(db.save(data.clone()).ok);
    assert_eq!(
        db.load().unwrap().unwrap().notes[0].content,
        data.notes[0].content
    );
}

#[test]
fn stores_and_replaces_attachment_indexes() {
    let dir = temp_dir();
    let mut db = open(&dir.path().join("notes.db"));
    let attachment = AttachmentRecord {
        id: "hash-1".into(),
        relative_path: "attachments/ha/hash-1.png".into(),
        file_name: "图片.png".into(),
        mime_type: "image/png".into(),
        byte_size: 123,
        sha256: "hash-1".into(),
        created_at: 5,
    };
    db.save_attachments(std::slice::from_ref(&attachment)).unwrap();
    assert_eq!(db.get_all_attachments().unwrap(), vec![attachment.clone()]);

    let data = sample_data();
    assert!(db.replace(data.clone(), std::slice::from_ref(&attachment)).ok);
    assert_eq!(db.get_all_attachments().unwrap(), vec![attachment]);

    assert!(db.replace(data, &[]).ok);
    assert!(db.get_all_attachments().unwrap().is_empty());
}

#[test]
fn creates_a_consistent_sqlite_snapshot() {
    let dir = temp_dir();
    let mut db = open(&dir.path().join("notes.db"));
    db.save(sample_data());
    let snapshot_path = dir.path().join("snapshot.db");
    db.create_snapshot(&snapshot_path).unwrap();

    let conn = Connection::open(&snapshot_path).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))
        .unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(version, 3);
}

#[test]
fn migrates_a_schema_v2_database_and_adds_typography_defaults() {
    let dir = temp_dir();
    let path = dir.path().join("notes.db");
    {
        let legacy = Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                r#"
      CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
      CREATE TABLE folders (id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at INTEGER NOT NULL) STRICT;
      CREATE TABLE notes (
        id TEXT PRIMARY KEY,
        folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE RESTRICT,
        title TEXT NOT NULL, content TEXT NOT NULL, text TEXT NOT NULL,
        pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
        created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
      ) STRICT;
      CREATE TABLE settings (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        theme TEXT NOT NULL, sort_by TEXT NOT NULL, sort_dir TEXT NOT NULL
      ) STRICT;
      CREATE TABLE attachments (
        id TEXT PRIMARY KEY, relative_path TEXT NOT NULL UNIQUE,
        file_name TEXT NOT NULL, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL,
        sha256 TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL
      ) STRICT;
      PRAGMA user_version = 2;
      INSERT INTO meta(key, value) VALUES('initialized', '1');
      INSERT INTO meta(key, value) VALUES('attachments_migrated', '1');
      INSERT INTO folders(id, name, created_at) VALUES('f1', '旧数据库', 1);
      INSERT INTO settings(id, theme, sort_by, sort_dir) VALUES(1, 'light', 'title', 'asc');
    "#,
            )
            .unwrap();
    }

    let upgraded = open(&path);
    let loaded = upgraded.load().unwrap().expect("initialized");
    assert_eq!(loaded.settings.theme, ThemePreference::Light);
    assert_eq!(loaded.settings.sort_by, SortKey::Title);
    assert_eq!(loaded.settings.sort_dir, SortDirection::Asc);
    assert_eq!(loaded.settings.font_family, FontFamily::System);
    assert_eq!(loaded.settings.font_size, 14);
}

#[test]
fn migrates_a_schema_v1_database_and_marks_attachments_for_extraction() {
    let dir = temp_dir();
    let path = dir.path().join("notes.db");
    {
        let legacy = Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                r#"
      CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
      CREATE TABLE folders (id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at INTEGER NOT NULL) STRICT;
      CREATE TABLE notes (
        id TEXT PRIMARY KEY,
        folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE RESTRICT,
        title TEXT NOT NULL, content TEXT NOT NULL, text TEXT NOT NULL,
        pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
        created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
      ) STRICT;
      CREATE TABLE settings (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        theme TEXT NOT NULL, sort_by TEXT NOT NULL, sort_dir TEXT NOT NULL
      ) STRICT;
      PRAGMA user_version = 1;
      INSERT INTO meta(key, value) VALUES('initialized', '1');
      INSERT INTO folders(id, name, created_at) VALUES('f1', '旧数据库', 1);
      INSERT INTO settings(id, theme, sort_by, sort_dir) VALUES(1, 'system', 'updatedAt', 'desc');
    "#,
            )
            .unwrap();
    }

    let upgraded = open(&path);
    assert!(upgraded.needs_attachment_migration());
    drop(upgraded);

    let conn = Connection::open(&path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    let has_attachments: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'attachments'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, 3);
    assert_eq!(has_attachments, 1);
    drop(conn);
    let _ = fs::metadata(&path);
}
