use freenotes_core::backup::{extract_notebook_data, is_notebook_data, parse_backup_content};
use freenotes_core::files::sanitize_export_name;
use freenotes_core::model::{Folder, Note, NotebookData, NotebookSettings};
use serde_json::{json, Value};

fn sample_data() -> Value {
    json!({
        "version": 1,
        "folders": [{ "id": "folder-1", "name": "备忘录", "createdAt": 1 }],
        "notes": [{
            "id": "note-1",
            "folderId": "folder-1",
            "title": "标题",
            "content": "<p>正文</p>",
            "text": "正文",
            "pinned": false,
            "createdAt": 1,
            "updatedAt": 2,
            "deletedAt": null
        }],
        "settings": { "theme": "system", "sortBy": "updatedAt", "sortDir": "desc", "fontFamily": "system", "fontSize": 14 }
    })
}

fn expected_data() -> NotebookData {
    NotebookData {
        version: 1,
        folders: vec![Folder {
            id: "folder-1".into(),
            name: "备忘录".into(),
            created_at: 1,
        }],
        notes: vec![Note {
            id: "note-1".into(),
            folder_id: "folder-1".into(),
            title: "标题".into(),
            content: "<p>正文</p>".into(),
            text: "正文".into(),
            pinned: false,
            created_at: 1,
            updated_at: 2,
            deleted_at: None,
        }],
        settings: NotebookSettings::default(),
    }
}

#[test]
fn parses_a_freenotes_backup_envelope() {
    let raw = json!({
        "format": "freenotes-backup",
        "formatVersion": 1,
        "appVersion": "1.0.11",
        "exportedAt": 123,
        "data": sample_data(),
    })
    .to_string();
    assert_eq!(parse_backup_content(&raw).unwrap(), expected_data());
}

#[test]
fn accepts_a_bare_notes_data_file() {
    let data = sample_data();
    assert_eq!(extract_notebook_data(&data).unwrap(), expected_data());
}

#[test]
fn directs_backup_manifests_to_their_zip_bundle() {
    let value = json!({
        "format": "freenotes-backup",
        "formatVersion": 2,
        "appVersion": "2.0.0",
        "exportedAt": 1,
        "data": sample_data(),
        "attachments": [],
    });
    let error = extract_notebook_data(&value).unwrap_err();
    assert!(error.contains("请选择 .freenotes.zip 完整备份"), "{error}");
}

#[test]
fn rejects_unsupported_future_envelope_versions() {
    let value = json!({
        "format": "freenotes-backup",
        "formatVersion": 3,
        "appVersion": "3.0.0",
        "exportedAt": 1,
        "data": sample_data(),
    });
    let error = extract_notebook_data(&value).unwrap_err();
    assert!(error.contains("备份格式版本不受支持"), "{error}");
}

#[test]
fn rejects_incomplete_note_data() {
    let mut data = sample_data();
    data["notes"] = json!([{ "id": "broken" }]);
    assert!(!is_notebook_data(&data));
    let error = parse_backup_content("{broken").unwrap_err();
    assert!(error.contains("有效的 JSON"), "{error}");
}

#[test]
fn sanitizes_export_file_names() {
    assert_eq!(
        sanitize_export_name("a/b\\c:d*e?f\"g<h>i|j", "fallback"),
        "a_b_c_d_e_f_g_h_i_j"
    );
    assert_eq!(sanitize_export_name("   ", "未命名备忘录"), "未命名备忘录");
    assert_eq!(sanitize_export_name("CON", "fallback"), "_CON");
}
