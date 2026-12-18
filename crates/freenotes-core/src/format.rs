//! Date labels and text helpers mirroring `src/renderer/lib/format.ts`.

use std::sync::LazyLock;

use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike};
use regex::Regex;

fn local_datetime(ms: i64) -> chrono::DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .or_else(|| Local.timestamp_millis_opt(0).single())
        .expect("unix epoch is representable")
}

fn start_of_day_ms(date: NaiveDate) -> i64 {
    let naive = date.and_hms_opt(0, 0, 0).expect("midnight is valid");
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

const WEEKDAYS: [char; 7] = ['日', '一', '二', '三', '四', '五', '六'];

/// Compact label used in the note list: clock, 昨天, 周X, M月D日 or Y/M/D.
pub fn format_list_date(timestamp: i64, now: i64) -> String {
    let date = local_datetime(timestamp);
    let today = local_datetime(now);
    let start_today = start_of_day_ms(today.date_naive());
    let start_date = start_of_day_ms(date.date_naive());
    let day_diff = ((start_today - start_date) as f64 / 86_400_000.0).round() as i64;

    if day_diff == 0 {
        return format!("{:02}:{:02}", date.hour(), date.minute());
    }
    if day_diff == 1 {
        return "昨天".to_string();
    }
    if (2..7).contains(&day_diff) {
        let weekday = date.weekday().num_days_from_sunday() as usize;
        return format!("周{}", WEEKDAYS[weekday]);
    }
    if date.year() == today.year() {
        return format!("{}月{}日", date.month(), date.day());
    }
    format!("{}/{}/{}", date.year(), date.month(), date.day())
}

/// Full date used in the editor header: `2026年1月9日 07:04`.
pub fn format_full_date(timestamp: i64) -> String {
    let date = local_datetime(timestamp);
    format!(
        "{}年{}月{}日 {:02}:{:02}",
        date.year(),
        date.month(),
        date.day(),
        date.hour(),
        date.minute()
    )
}

/// Clock label `HH:MM`.
pub fn format_clock(timestamp: i64) -> String {
    let date = local_datetime(timestamp);
    format!("{:02}:{:02}", date.hour(), date.minute())
}

pub fn note_count_label(count: usize) -> String {
    format!("{count} 条备忘录")
}

pub fn folder_count_label(count: usize) -> String {
    count.to_string()
}

/// Collapse whitespace runs into single spaces and trim.
pub fn clean_title(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Number of non-whitespace characters.
pub fn count_characters(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

static LATIN_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9]+(?:['’-][A-Za-z0-9]+)*").unwrap());

/// Count latin words plus CJK characters.
pub fn count_words(text: &str) -> usize {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let latin = LATIN_WORD.find_iter(trimmed).count();
    let cjk = trimmed
        .chars()
        .filter(|c| matches!(*c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'))
        .count();
    latin + cjk
}

pub fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            other => out.push(other),
        }
    }
    out
}

static RE_STYLE_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<style[\s\S]*?</style>").unwrap());
static RE_SCRIPT_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script[\s\S]*?</script>").unwrap());
static RE_BR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
static RE_BLOCK_CLOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)</(p|div|li|h[1-6]|blockquote|tr|pre)>").unwrap()
});
static RE_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static RE_ENTITY_39: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&#0?39;").unwrap());
static RE_SPACES_BEFORE_NL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[ \t]+\n").unwrap());
static RE_MANY_NL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
static RE_NBSP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&nbsp;").unwrap());
static RE_AMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&amp;").unwrap());
static RE_LT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&lt;").unwrap());
static RE_GT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&gt;").unwrap());
static RE_QUOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&quot;").unwrap());

/// Convert rich-text HTML into readable plain text (same pipeline as the
/// original `stripHtml`).
pub fn strip_html(html: &str) -> String {
    let mut text = RE_STYLE_BLOCK.replace_all(html, " ").into_owned();
    text = RE_SCRIPT_BLOCK.replace_all(&text, " ").into_owned();
    text = RE_BR.replace_all(&text, "\n").into_owned();
    text = RE_BLOCK_CLOSE.replace_all(&text, "\n").into_owned();
    text = RE_TAG.replace_all(&text, " ").into_owned();
    text = RE_NBSP.replace_all(&text, " ").into_owned();
    text = RE_AMP.replace_all(&text, "&").into_owned();
    text = RE_LT.replace_all(&text, "<").into_owned();
    text = RE_GT.replace_all(&text, ">").into_owned();
    text = RE_QUOT.replace_all(&text, "\"").into_owned();
    text = RE_ENTITY_39.replace_all(&text, "'").into_owned();
    text = RE_SPACES_BEFORE_NL.replace_all(&text, "\n").into_owned();
    text = RE_MANY_NL.replace_all(&text, "\n\n").into_owned();
    text.trim().to_string()
}
