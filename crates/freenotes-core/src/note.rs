//! Note helpers mirroring `src/renderer/lib/note.ts`.

use std::cmp::Ordering;

use crate::format::clean_title;
use crate::model::{Note, NotebookData, SortDirection, SortKey};

/// Collapse whitespace to single spaces and trim (mirrors `collapseSearchText`).
pub fn collapse_search_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Compare two titles the way `localeCompare(..., { numeric: true, sensitivity: 'base' })`
/// does for ASCII text: case-insensitive with natural number ordering.
/// CJK strings fall back to code point ordering (no ICU collation dependency).
pub fn compare_titles(a: &str, b: &str) -> Ordering {
    let a_chars: Vec<char> = a.to_lowercase().chars().collect();
    let b_chars: Vec<char> = b.to_lowercase().chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    while i < a_chars.len() && j < b_chars.len() {
        if a_chars[i].is_ascii_digit() && b_chars[j].is_ascii_digit() {
            let (a_start, b_start) = (i, j);
            while i < a_chars.len() && a_chars[i].is_ascii_digit() {
                i += 1;
            }
            while j < b_chars.len() && b_chars[j].is_ascii_digit() {
                j += 1;
            }
            let a_num: String = a_chars[a_start..i].iter().collect();
            let b_num: String = b_chars[b_start..j].iter().collect();
            let a_trim = a_num.trim_start_matches('0');
            let b_trim = b_num.trim_start_matches('0');
            let ord = a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim))
                .then_with(|| a_num.len().cmp(&b_num.len()));
            if ord != Ordering::Equal {
                return ord;
            }
            continue;
        }
        if a_chars[i] != b_chars[j] {
            return a_chars[i].cmp(&b_chars[j]);
        }
        i += 1;
        j += 1;
    }
    (a_chars.len() - i).cmp(&(b_chars.len() - j))
}

/// Sort notes according to the selected sort key and direction.
pub fn sort_notes(notes: &[Note], sort_by: SortKey, direction: SortDirection) -> Vec<Note> {
    let factor = if direction == SortDirection::Asc { 1 } else { -1 };
    let mut sorted = notes.to_vec();
    sorted.sort_by(|a, b| {
        let ord = match sort_by {
            SortKey::Title => {
                let a_title = title_for_sort(a);
                let b_title = title_for_sort(b);
                compare_titles(&a_title, &b_title)
            }
            SortKey::CreatedAt => a.created_at.cmp(&b.created_at),
            SortKey::UpdatedAt => a.updated_at.cmp(&b.updated_at),
        };
        if factor == 1 {
            ord
        } else {
            ord.reverse()
        }
    });
    sorted
}

fn title_for_sort(note: &Note) -> String {
    let cleaned = clean_title(&note.title);
    if !cleaned.is_empty() {
        return cleaned;
    }
    let trimmed = note.text.trim();
    trimmed
        .split('\n')
        .next()
        .map(|line| line.trim().to_string())
        .unwrap_or_default()
}

/// Short plain-text preview for the note list (`getNotePreview`).
pub fn get_note_preview(note: &Note, max_length: usize) -> String {
    let text = collapse_search_text(&note.text);
    if text.is_empty() {
        return "空白备忘录".to_string();
    }
    if text.chars().count() > max_length {
        let head: String = text.chars().take(max_length).collect();
        format!("{}…", head.trim_end())
    } else {
        text
    }
}

pub fn active_notes(data: &NotebookData) -> Vec<&Note> {
    data.notes.iter().filter(|note| note.deleted_at.is_none()).collect()
}

pub fn trashed_notes(data: &NotebookData) -> Vec<&Note> {
    data.notes.iter().filter(|note| note.deleted_at.is_some()).collect()
}

pub fn notes_in_folder<'a>(data: &'a NotebookData, folder_id: &str) -> Vec<&'a Note> {
    data.notes
        .iter()
        .filter(|note| note.deleted_at.is_none() && note.folder_id == folder_id)
        .collect()
}

pub fn first_line(text: &str) -> String {
    text.split('\n')
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_string()
}

/// Create a fresh, empty note in a folder.
pub fn create_note(folder_id: &str, now: i64) -> Note {
    Note {
        id: uuid::Uuid::new_v4().to_string(),
        folder_id: folder_id.to_string(),
        title: String::new(),
        content: String::new(),
        text: String::new(),
        pinned: false,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    }
}

/// Partial update for a note. Title/content/text changes advance `updatedAt`;
/// pinning, moving, trashing or no-op writes do not.
#[derive(Clone, Debug, Default)]
pub struct NotePatch {
    pub title: Option<String>,
    pub content: Option<String>,
    pub text: Option<String>,
    pub pinned: Option<bool>,
    pub folder_id: Option<String>,
    /// `Some(None)` restores from trash; `Some(Some(ts))` moves to trash.
    pub deleted_at: Option<Option<i64>>,
}

/// Apply a patch to one note in place (mirrors `applyNotePatch`).
pub fn apply_note_patch(notes: &mut [Note], note_id: &str, patch: &NotePatch, now: i64) {
    for note in notes.iter_mut() {
        if note.id != note_id {
            continue;
        }
        let touches_content = patch.title.as_ref().is_some_and(|v| *v != note.title)
            || patch.content.as_ref().is_some_and(|v| *v != note.content)
            || patch.text.as_ref().is_some_and(|v| *v != note.text);

        if let Some(value) = &patch.title {
            note.title = value.clone();
        }
        if let Some(value) = &patch.content {
            note.content = value.clone();
        }
        if let Some(value) = &patch.text {
            note.text = value.clone();
        }
        if let Some(value) = patch.pinned {
            note.pinned = value;
        }
        if let Some(value) = &patch.folder_id {
            note.folder_id = value.clone();
        }
        if let Some(value) = patch.deleted_at {
            note.deleted_at = value;
        }
        if touches_content {
            note.updated_at = now;
        }
    }
}
