use freenotes_core::model::Note;
use freenotes_core::search::{
    build_search_index, display_note_title, highlight_terms, parse_search_query, search_notes,
    search_notes_from_index, SearchCache,
};

fn make_note(id: &str, overrides: impl FnOnce(&mut Note)) -> Note {
    let mut note = Note {
        id: id.to_string(),
        folder_id: "folder".to_string(),
        title: String::new(),
        content: String::new(),
        text: String::new(),
        pinned: false,
        created_at: 1_700_000_000_000,
        updated_at: 1_700_000_000_000,
        deleted_at: None,
    };
    overrides(&mut note);
    note
}

#[test]
fn parse_query_splits_on_whitespace_and_removes_duplicates() {
    let parsed = parse_search_query("  hello   WORLD hello ");
    assert_eq!(parsed.display_tokens, vec!["hello", "WORLD"]);
}

#[test]
fn parse_query_keeps_quoted_phrases_intact() {
    let parsed = parse_search_query("\"local first\" notes");
    assert_eq!(parsed.display_tokens, vec!["local first", "notes"]);
}

#[test]
fn parse_query_normalizes_case_and_accents() {
    let parsed = parse_search_query("Café");
    assert_eq!(parsed.normalized_tokens, vec!["cafe"]);
}

fn fixture_notes() -> Vec<Note> {
    vec![
        make_note("body", |n| {
            n.title = "日常记录".into();
            n.text = "今天想到一个关于灵感整理的方法。".into();
            n.updated_at = 200;
        }),
        make_note("title", |n| {
            n.title = "灵感清单".into();
            n.text = "散步时想到的几件事。".into();
            n.updated_at = 100;
        }),
        make_note("deleted", |n| {
            n.title = "灵感回收站".into();
            n.text = "不应该出现在搜索结果里".into();
            n.deleted_at = Some(300);
            n.updated_at = 300;
        }),
        make_note("other", |n| {
            n.title = "旅行".into();
            n.text = "去海边住两天。".into();
            n.updated_at = 50;
        }),
    ]
}

#[test]
fn searches_title_and_body_in_chinese() {
    let notes = fixture_notes();
    let results = search_notes(&notes, "灵感");
    let ids: Vec<&str> = results.iter().map(|r| r.note_id.as_str()).collect();
    assert_eq!(ids, vec!["title", "body"]);
    for result in &results {
        let note = notes.iter().find(|n| n.id == result.note_id).unwrap();
        assert!(result.snippet.contains("灵感") || note.title.contains("灵感"));
    }
    let body_snippet = results
        .iter()
        .find(|r| r.note_id == "body")
        .map(|r| r.snippet.clone())
        .unwrap();
    let index = body_snippet.find("灵感").unwrap() as i64;
    assert!(index < 45, "snippet matched too late: {body_snippet}");
}

#[test]
fn requires_every_term_to_match() {
    let notes = fixture_notes();
    assert_eq!(search_notes(&notes, "灵感 散步").len(), 1);
    assert_eq!(search_notes(&notes, "灵感 海边").len(), 0);
}

#[test]
fn supports_quoted_phrases_and_english_case_folding() {
    let english = vec![
        make_note("english", |n| {
            n.title = "Ideas".into();
            n.text = "A local-first note taking app.".into();
            n.updated_at = 2;
        }),
        make_note("english-2", |n| {
            n.title = "Other".into();
            n.text = "Local note taking.".into();
            n.updated_at = 1;
        }),
    ];
    let ids: Vec<String> = search_notes(&english, "\"local-first\" note")
        .into_iter()
        .map(|r| r.note_id)
        .collect();
    assert_eq!(ids, vec!["english"]);
    assert_eq!(search_notes(&english, "LOCAL NOTE").len(), 2);
}

#[test]
fn excludes_notes_in_trash() {
    let notes = fixture_notes();
    assert_eq!(search_notes(&notes, "回收站").len(), 0);
}

#[test]
fn prefers_title_matches_over_body_matches() {
    let notes = fixture_notes();
    let results = search_notes(&notes, "灵感");
    assert!(results[0].matched_title);
}

#[test]
fn never_returns_results_for_empty_query() {
    let notes = fixture_notes();
    assert!(search_notes(&notes, "   ").is_empty());
    assert!(highlight_terms("   ").is_empty());
}

#[test]
fn prepared_index_matches_stateless_search() {
    let notes = fixture_notes();
    let index = build_search_index(&notes);
    assert_eq!(
        search_notes_from_index(&index, "灵感"),
        search_notes(&notes, "灵感")
    );
    assert_eq!(
        search_notes_from_index(&index, "灵感 散步"),
        search_notes(&notes, "灵感 散步")
    );
}

#[test]
fn cache_reuses_unchanged_entries_and_rebuilds_changed_notes() {
    let mut notes = fixture_notes();
    let mut cache = SearchCache::new();
    let first = cache.search(&notes, "灵感");
    assert_eq!(first.len(), 2);

    let changed = make_note("title", |n| {
        n.title = "新的灵感标题".into();
        n.text = "散步时想到的几件事。".into();
        n.updated_at = 100;
    });
    let position = notes.iter().position(|n| n.id == "title").unwrap();
    notes[position] = changed;
    let results = cache.search(&notes, "新的灵感");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].note_id, "title");
}

#[test]
fn falls_back_to_first_line_when_note_has_no_title() {
    let note = make_note("untitled", |n| {
        n.text = "没有标题的第一行\n第二行".into();
    });
    assert_eq!(display_note_title(&note), "没有标题的第一行");
}
