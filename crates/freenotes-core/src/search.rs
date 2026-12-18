//! Full-text search mirroring `src/renderer/lib/search.ts`.
//!
//! Semantics preserved from the original:
//! - split the query on whitespace, keep `"quoted phrases"` intact,
//! - every term must match (title or body),
//! - NFKD + strip accents + NFKC + lowercase normalization,
//! - title hits are weighted above body hits, pinned notes get a tiny boost,
//! - snippets are cut around the earliest match,
//! - trashed notes never show up in results.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::format::clean_title;
use crate::model::{Note, SearchResultDto};

static QUERY_PIECE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""[^"]+"|\S+"#).unwrap());

/// Normalize text for case- and accent-insensitive matching.
pub fn normalize(value: &str) -> String {
    let stripped: String = value
        .nfkd()
        .filter(|ch| !unicode_normalization::char::is_combining_mark(*ch))
        .collect();
    let composed: String = stripped.nfkc().collect();
    composed.to_lowercase()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedQuery {
    pub display_tokens: Vec<String>,
    pub normalized_tokens: Vec<String>,
}

/// Parse a search query into display tokens and normalized tokens.
pub fn parse_search_query(query: &str) -> ParsedQuery {
    let mut seen: HashSet<String> = HashSet::new();
    let mut display_tokens = Vec::new();
    let mut normalized_tokens = Vec::new();

    for piece in QUERY_PIECE.find_iter(query).map(|m| m.as_str()) {
        let without_leading = piece.strip_prefix('"').unwrap_or(piece);
        let without_quotes = without_leading.strip_suffix('"').unwrap_or(without_leading);
        let display = without_quotes.trim();
        if display.is_empty() {
            continue;
        }
        let normalized = normalize(display);
        if normalized.is_empty() || !seen.insert(normalized.clone()) {
            continue;
        }
        display_tokens.push(display.to_string());
        normalized_tokens.push(normalized);
    }

    ParsedQuery {
        display_tokens,
        normalized_tokens,
    }
}

fn find_chars(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn count_occurrences(haystack: &[char], needle: &[char]) -> i64 {
    if needle.is_empty() {
        return 0;
    }
    let mut count = 0i64;
    let mut index = 0usize;
    let step = needle.len().max(1);
    while index + needle.len() <= haystack.len() {
        if &haystack[index..index + needle.len()] == needle {
            count += 1;
            index += step;
        } else {
            index += 1;
        }
    }
    count
}

pub fn note_plain_text(note: &Note) -> String {
    note.text.clone()
}

/// Display title: cleaned title, else first non-empty body line, else fallback.
pub fn display_note_title(note: &Note) -> String {
    let title = clean_title(&note.title);
    if !title.is_empty() {
        return title;
    }
    let first_line = note
        .text
        .split('\n')
        .map(str::trim)
        .find(|line| !line.is_empty());
    match first_line {
        Some(line) if !line.is_empty() => line.chars().take(80).collect(),
        _ => "新建备忘录".to_string(),
    }
}

/// Pre-normalized search entry for one note.
#[derive(Clone, Debug)]
pub struct SearchIndexEntry {
    pub note_id: String,
    pub pinned: bool,
    pub updated_at: i64,
    pub title: String,
    pub normalized_title: Vec<char>,
    pub normalized_body: Vec<char>,
    pub normalized_all: Vec<char>,
    pub collapsed_body: String,
    pub normalized_collapsed_body: Vec<char>,
}

impl SearchIndexEntry {
    pub fn from_note(note: &Note) -> Self {
        let title = display_note_title(note);
        let body = note_plain_text(note);
        let collapsed_body = body.split_whitespace().collect::<Vec<_>>().join(" ");
        let normalized_title: Vec<char> = normalize(&title).chars().collect();
        let normalized_body: Vec<char> = normalize(&body).chars().collect();
        let mut normalized_all = Vec::with_capacity(normalized_title.len() + 1 + normalized_body.len());
        normalized_all.extend_from_slice(&normalized_title);
        normalized_all.push('\n');
        normalized_all.extend_from_slice(&normalized_body);
        let normalized_collapsed_body: Vec<char> = normalize(&collapsed_body).chars().collect();
        Self {
            note_id: note.id.clone(),
            pinned: note.pinned,
            updated_at: note.updated_at,
            title,
            normalized_title,
            normalized_body,
            normalized_all,
            collapsed_body,
            normalized_collapsed_body,
        }
    }

    fn fingerprint(note: &Note) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        note.title.hash(&mut hasher);
        note.text.hash(&mut hasher);
        note.pinned.hash(&mut hasher);
        note.updated_at.hash(&mut hasher);
        hasher.finish()
    }
}

/// Build a fresh search index for all non-deleted notes.
pub fn build_search_index(notes: &[Note]) -> Vec<SearchIndexEntry> {
    notes
        .iter()
        .filter(|note| note.deleted_at.is_none())
        .map(SearchIndexEntry::from_note)
        .collect()
}

fn build_snippet(entry: &SearchIndexEntry, normalized_tokens: &[String]) -> String {
    let body: Vec<char> = entry.collapsed_body.chars().collect();
    if body.is_empty() {
        return "空白备忘录".to_string();
    }
    let lower = &entry.normalized_collapsed_body;

    let mut match_index: Option<usize> = None;
    let mut match_length = 0usize;
    for token in normalized_tokens {
        let needle: Vec<char> = token.chars().collect();
        if let Some(index) = find_chars(lower, &needle) {
            if match_index.is_none_or(|current| index < current) {
                match_index = Some(index);
                match_length = needle.len();
            }
        }
    }

    let Some(match_index) = match_index else {
        if body.len() > 180 {
            let head: String = body[..180].iter().collect();
            return format!("{}…", head.trim_end());
        }
        return entry.collapsed_body.clone();
    };

    let before = 22usize;
    let after = 120usize;
    let mut start = match_index.saturating_sub(before);
    let mut end = (match_index + match_length + after).min(body.len());

    if start > 0 {
        if let Some(next_space) = (start..body.len()).find(|&i| body[i] == ' ') {
            if next_space < match_index {
                start = next_space + 1;
            }
        }
    }
    if end < body.len() && !body.is_empty() {
        let from = (match_index + match_length).min(body.len() - 1);
        let to = end.min(body.len() - 1);
        if from <= to {
            if let Some(previous_space) = (from..=to).rev().find(|&i| body[i] == ' ') {
                if previous_space > match_index + match_length {
                    end = previous_space;
                }
            }
        }
    }

    let prefix = if start > 0 { "…" } else { "" };
    let suffix = if end < body.len() { "…" } else { "" };
    let slice_end = end.max(start).min(body.len());
    let middle: String = body[start.min(slice_end)..slice_end].iter().collect();
    format!("{prefix}{}{suffix}", middle.trim())
}

struct Scored {
    result: SearchResultDto,
    updated_at: i64,
}

fn score_entry(entry: &SearchIndexEntry, tokens: &[Vec<char>], first_token: &[char]) -> Option<Scored> {
    if !tokens
        .iter()
        .all(|token| find_chars(&entry.normalized_all, token).is_some())
    {
        return None;
    }

    let mut score = 0i64;
    let mut matched_title = false;
    for token in tokens {
        let title_hits = count_occurrences(&entry.normalized_title, token);
        let body_hits = count_occurrences(&entry.normalized_body, token);
        if title_hits > 0 {
            matched_title = true;
            score += 20 + title_hits * 8;
        }
        score += body_hits.min(12) * 2;
    }
    if entry.normalized_title.starts_with(first_token) {
        score += 10;
    }
    if entry.pinned {
        score += 1;
    }

    let normalized_tokens: Vec<String> = tokens.iter().map(|t| t.iter().collect()).collect();
    let snippet = build_snippet(entry, &normalized_tokens);
    Some(Scored {
        result: SearchResultDto {
            note_id: entry.note_id.clone(),
            score,
            matched_title,
            snippet,
        },
        updated_at: entry.updated_at,
    })
}

fn rank(entries: Vec<&SearchIndexEntry>, normalized_tokens: &[String]) -> Vec<SearchResultDto> {
    if normalized_tokens.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<Vec<char>> = normalized_tokens.iter().map(|t| t.chars().collect()).collect();
    let first_token = &tokens[0];
    let mut scored: Vec<Scored> = entries
        .into_iter()
        .filter_map(|entry| score_entry(entry, &tokens, first_token))
        .collect();
    scored.sort_by(|a, b| {
        b.result
            .score
            .cmp(&a.result.score)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    scored.into_iter().map(|s| s.result).collect()
}

/// Search over a prebuilt index (same results as `search_notes`).
pub fn search_notes_from_index(entries: &[SearchIndexEntry], query: &str) -> Vec<SearchResultDto> {
    let parsed = parse_search_query(query);
    rank(entries.iter().collect(), &parsed.normalized_tokens)
}

/// Stateless search over a slice of notes.
pub fn search_notes(notes: &[Note], query: &str) -> Vec<SearchResultDto> {
    let parsed = parse_search_query(query);
    if parsed.normalized_tokens.is_empty() {
        return Vec::new();
    }
    let entries = build_search_index(notes);
    rank(entries.iter().collect(), &parsed.normalized_tokens)
}

/// Display tokens used to highlight matched terms in the UI.
pub fn highlight_terms(query: &str) -> Vec<String> {
    parse_search_query(query).display_tokens
}

struct CacheEntry {
    fingerprint: u64,
    entry: SearchIndexEntry,
}

/// Incremental in-memory index: unchanged notes are reused between searches,
/// only edited notes are re-normalized.
#[derive(Default)]
pub struct SearchCache {
    entries: HashMap<String, CacheEntry>,
}

impl SearchCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Search the notes, updating the cache for changed notes only.
    pub fn search(&mut self, notes: &[Note], query: &str) -> Vec<SearchResultDto> {
        let parsed = parse_search_query(query);
        if parsed.normalized_tokens.is_empty() {
            return Vec::new();
        }

        let mut order: Vec<String> = Vec::with_capacity(notes.len());
        for note in notes {
            if note.deleted_at.is_some() {
                self.entries.remove(&note.id);
                continue;
            }
            let fingerprint = SearchIndexEntry::fingerprint(note);
            let needs_rebuild = self
                .entries
                .get(&note.id)
                .map(|cached| cached.fingerprint != fingerprint)
                .unwrap_or(true);
            if needs_rebuild {
                self.entries.insert(
                    note.id.clone(),
                    CacheEntry {
                        fingerprint,
                        entry: SearchIndexEntry::from_note(note),
                    },
                );
            }
            order.push(note.id.clone());
        }

        let matched_entries: Vec<&SearchIndexEntry> = order
            .iter()
            .filter_map(|id| self.entries.get(id).map(|cached| &cached.entry))
            .collect();
        rank(matched_entries, &parsed.normalized_tokens)
    }
}
