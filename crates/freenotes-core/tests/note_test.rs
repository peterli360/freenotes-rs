use freenotes_core::model::Note;
use freenotes_core::note::{apply_note_patch, NotePatch};

fn make_note() -> Note {
    Note {
        id: "note-1".into(),
        folder_id: "folder-1".into(),
        title: "标题".into(),
        content: "<p>正文</p>".into(),
        text: "正文".into(),
        pinned: false,
        created_at: 1_000,
        updated_at: 2_000,
        deleted_at: None,
    }
}

#[test]
fn does_not_advance_updated_at_for_a_noop_content_write() {
    let mut notes = vec![make_note()];
    let patch = NotePatch {
        content: Some("<p>正文</p>".into()),
        text: Some("正文".into()),
        ..Default::default()
    };
    apply_note_patch(&mut notes, "note-1", &patch, 9_000);
    assert_eq!(notes[0].updated_at, 2_000);
}

#[test]
fn does_not_advance_updated_at_when_pinning_or_moving_a_note() {
    let mut notes = vec![make_note()];
    apply_note_patch(
        &mut notes,
        "note-1",
        &NotePatch {
            pinned: Some(true),
            ..Default::default()
        },
        9_000,
    );
    assert_eq!(notes[0].updated_at, 2_000);

    apply_note_patch(
        &mut notes,
        "note-1",
        &NotePatch {
            folder_id: Some("folder-2".into()),
            ..Default::default()
        },
        9_000,
    );
    assert_eq!(notes[0].updated_at, 2_000);

    apply_note_patch(
        &mut notes,
        "note-1",
        &NotePatch {
            deleted_at: Some(Some(8_000)),
            ..Default::default()
        },
        9_000,
    );
    assert_eq!(notes[0].updated_at, 2_000);
    assert_eq!(notes[0].deleted_at, Some(8_000));
}

#[test]
fn advances_updated_at_only_when_title_or_body_really_changes() {
    let mut notes = vec![make_note()];
    apply_note_patch(
        &mut notes,
        "note-1",
        &NotePatch {
            title: Some("新标题".into()),
            ..Default::default()
        },
        9_000,
    );
    assert_eq!(notes[0].updated_at, 9_000);

    let mut notes = vec![make_note()];
    apply_note_patch(
        &mut notes,
        "note-1",
        &NotePatch {
            content: Some("<p>新正文</p>".into()),
            text: Some("新正文".into()),
            ..Default::default()
        },
        9_000,
    );
    assert_eq!(notes[0].updated_at, 9_000);

    let mut notes = vec![make_note()];
    apply_note_patch(
        &mut notes,
        "note-1",
        &NotePatch {
            title: Some("标题".into()),
            ..Default::default()
        },
        9_000,
    );
    assert_eq!(notes[0].updated_at, 2_000);
}

#[test]
fn leaves_all_other_notes_untouched() {
    let mut other = make_note();
    other.id = "note-2".into();
    other.title = "另一条".into();
    other.updated_at = 3_000;
    let mut notes = vec![make_note(), other.clone()];
    apply_note_patch(
        &mut notes,
        "note-1",
        &NotePatch {
            title: Some("新标题".into()),
            ..Default::default()
        },
        9_000,
    );
    assert_eq!(notes[1], other);
}
