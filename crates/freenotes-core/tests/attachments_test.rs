use std::fs;

use base64::Engine;
use freenotes_core::attachments::{
    asset_url_for, migrate_notebook_inline_images, referenced_attachment_paths, AttachmentStore,
};
use freenotes_core::backup_bundle::{
    cleanup_backup_inspection, export_backup_to, import_backup_attachments, read_backup_bundle,
};
use freenotes_core::database::NotebookDatabase;
use freenotes_core::model::{AttachmentRecord, Note, NotebookData};
use freenotes_core::seed::create_seed_data;

fn setup() -> (tempfile::TempDir, NotebookDatabase, AttachmentStore) {
    let dir = tempfile::tempdir().unwrap();
    let db = NotebookDatabase::new(dir.path().join("notes.db")).unwrap();
    let store = AttachmentStore::new(dir.path()).unwrap();
    (dir, db, store)
}

#[test]
fn saves_attachments_content_addressed_and_deduplicates() {
    let (_dir, db, store) = setup();
    let bytes = b"fake png bytes";
    let first = store
        .save_buffer(&db, bytes, "photo.png", "image/png")
        .unwrap();
    let second = store
        .save_buffer(&db, bytes, "photo-copy.png", "image/png")
        .unwrap();
    assert_eq!(first.relative_path, second.relative_path);
    assert!(first.relative_path.starts_with("attachments/"));
    assert!(first.relative_path.ends_with(".png"));
    let on_disk = store
        .resolve_relative_path(&first.relative_path)
        .unwrap();
    assert_eq!(fs::read(on_disk).unwrap(), bytes);

    let records = db.get_all_attachments().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].relative_path, first.relative_path);
    assert_eq!(records[0].byte_size, bytes.len() as i64);

    assert!(store.save_buffer(&db, b"", "a.png", "image/png").is_err());
    assert!(store.save_buffer(&db, b"x", "a.txt", "text/plain").is_err());
    assert!(store.resolve_relative_path("../evil").is_err());
}

#[test]
fn migrates_inline_images_and_inlines_them_back() {
    let (_dir, db, store) = setup();
    let payload = base64::engine::general_purpose::STANDARD.encode(b"tiny-image");
    let html = format!("<p>图</p><img src=\"data:image/png;base64,{payload}\" />");
    assert_eq!(
        referenced_attachment_paths(&html).len(),
        0,
        "data urls are not asset urls"
    );

    let (migrated, attachments) = store.migrate_inline_images(&db, &html);
    assert_eq!(attachments.len(), 1);
    assert!(!migrated.contains("data:image"));
    let url = asset_url_for(&attachments[0].relative_path);
    assert!(migrated.contains(&url));

    let paths = referenced_attachment_paths(&migrated);
    assert!(paths.contains(&attachments[0].relative_path));

    let inlined = store.inline_assets(&migrated).unwrap();
    assert!(inlined.contains(&format!("data:image/png;base64,{payload}")));
    assert!(!inlined.contains("freenotes-asset://"));
}

#[test]
fn migrates_inline_images_for_a_whole_notebook() {
    let (_dir, db, store) = setup();
    let payload = base64::engine::general_purpose::STANDARD.encode(b"tiny-image");
    let mut data = create_seed_data(1_000);
    data.notes[0].content = format!("<p>x</p><img src=\"data:image/png;base64,{payload}\">");
    let (migrated, attachments) = migrate_notebook_inline_images(&data, &store, &db);
    assert_eq!(attachments.len(), 1);
    assert!(migrated.notes[0].content.contains("freenotes-asset:///"));
    let unchanged = migrate_notebook_inline_images(&data, &store, &db);
    assert_eq!(unchanged.1.len(), 1);
}

#[test]
fn exports_and_restores_a_backup_bundle_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let source_dir = dir.path().join("source");
    fs::create_dir_all(&source_dir).unwrap();
    let mut db = NotebookDatabase::new(source_dir.join("notes.db")).unwrap();
    let store = AttachmentStore::new(&source_dir).unwrap();

    let bytes = b"attachment-bytes-123";
    let record = store
        .save_buffer(&db, bytes, "pic.png", "image/png")
        .unwrap();
    let mut data = create_seed_data(1_000);
    data.notes[0].content = format!(
        "<p>有图</p><img src=\"{}\">",
        asset_url_for(&record.relative_path)
    );
    assert!(db.save(data.clone()).ok);

    let zip_path = dir.path().join("backup.freenotes.zip");
    export_backup_to(&data, &store, &db, "0.1.0", &zip_path).unwrap();
    assert!(zip_path.exists());

    // Inspect and validate the bundle. SQLite returns notes ordered by
    // created_at, so compare notes in a stable id order.
    let sorted = |mut d: NotebookData| {
        d.notes.sort_by(|a, b| a.id.cmp(&b.id));
        d
    };
    let inspection = read_backup_bundle(&zip_path, dir.path()).unwrap();
    assert_eq!(sorted(inspection.data.clone()), sorted(data.clone()));
    assert_eq!(inspection.attachments.len(), 1);
    assert_eq!(inspection.attachments[0].sha256, record.sha256);

    // Import into a brand new data directory.
    let target_dir = dir.path().join("target");
    fs::create_dir_all(&target_dir).unwrap();
    let mut target_db = NotebookDatabase::new(target_dir.join("notes.db")).unwrap();
    let target_store = AttachmentStore::new(&target_dir).unwrap();
    let imported = import_backup_attachments(&inspection, &target_store, &target_db).unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].relative_path, record.relative_path);
    assert_eq!(
        fs::read(
            target_store
                .resolve_relative_path(&imported[0].relative_path)
                .unwrap()
        )
        .unwrap(),
        bytes
    );
    assert!(target_db.replace(data.clone(), &imported).ok);
    assert_eq!(sorted(target_db.load().unwrap().unwrap()), sorted(data));

    cleanup_backup_inspection(inspection);
    assert!(!dir.path().join("source").join("backup.json").exists());
}

#[test]
fn rejects_tampered_backup_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let source_dir = dir.path().join("source");
    fs::create_dir_all(&source_dir).unwrap();
    let mut db = NotebookDatabase::new(source_dir.join("notes.db")).unwrap();
    let store = AttachmentStore::new(&source_dir).unwrap();
    let record = store.save_buffer(&db, b"bytes", "pic.png", "image/png").unwrap();
    let mut data = create_seed_data(1_000);
    data.notes[0].content = format!("<img src=\"{}\">", asset_url_for(&record.relative_path));
    db.save(data.clone());
    let zip_path = dir.path().join("backup.freenotes.zip");
    export_backup_to(&data, &store, &db, "0.1.0", &zip_path).unwrap();

    // Rewrite the archive replacing the attachment payload with different bytes.
    let file = fs::File::open(&zip_path).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let tampered_path = dir.path().join("tampered.zip");
    let out = fs::File::create(&tampered_path).unwrap();
    let mut writer = zip::ZipWriter::new(out);
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let options = zip::write::SimpleFileOptions::default();
        if name == "backup.json" {
            writer.start_file(name, options).unwrap();
            std::io::copy(&mut entry, &mut writer).unwrap();
        } else {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"tampered").unwrap();
        }
    }
    use std::io::Write;
    writer.finish().unwrap();

    let error = read_backup_bundle(&tampered_path, dir.path()).err().unwrap();
    assert!(error.contains("备份附件大小校验失败") || error.contains("备份附件校验失败"), "{error}");
}

#[test]
fn attachment_record_shape_is_compatible() {
    let record: AttachmentRecord = serde_json::from_value(serde_json::json!({
        "id": "h",
        "relativePath": "attachments/hh/h.png",
        "fileName": "h.png",
        "mimeType": "image/png",
        "byteSize": 1,
        "sha256": "h",
        "createdAt": 1
    }))
    .unwrap();
    assert_eq!(record.relative_path, "attachments/hh/h.png");
    let note = Note {
        id: "n".into(),
        folder_id: "f".into(),
        title: String::new(),
        content: String::new(),
        text: String::new(),
        pinned: false,
        created_at: 0,
        updated_at: 0,
        deleted_at: None,
    };
    let data = NotebookData {
        version: 1,
        folders: vec![],
        notes: vec![note],
        settings: Default::default(),
    };
    let json = serde_json::to_value(&data).unwrap();
    assert!(json["notes"][0].get("folderId").is_some());
    assert!(json["notes"][0].get("deletedAt").is_some());
}
