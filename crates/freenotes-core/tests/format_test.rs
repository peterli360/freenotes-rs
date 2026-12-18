use chrono::{Local, TimeZone};
use freenotes_core::data::normalize_data;
use freenotes_core::format::{
    count_words, format_full_date, format_list_date, strip_html,
};
use freenotes_core::model::{NotebookData, NotebookSettings};
use serde_json::json;

fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
    Local
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("valid local time")
        .timestamp_millis()
}

#[test]
fn shows_a_clock_for_today() {
    let now = local_ms(2026, 11, 22, 17, 30);
    assert_eq!(format_list_date(local_ms(2026, 11, 22, 8, 5), now), "08:05");
}

#[test]
fn shows_yesterday_and_weekday_labels() {
    let now = local_ms(2026, 11, 22, 17, 30);
    assert_eq!(format_list_date(local_ms(2026, 11, 21, 12, 0), now), "昨天");
    assert_eq!(format_list_date(local_ms(2026, 11, 19, 12, 0), now), "周四");
}

#[test]
fn shows_a_month_day_label_in_the_same_year() {
    let now = local_ms(2026, 11, 22, 17, 30);
    assert_eq!(format_list_date(local_ms(2026, 2, 3, 12, 0), now), "2月3日");
}

#[test]
fn includes_the_year_for_older_items() {
    let now = local_ms(2026, 11, 22, 17, 30);
    assert_eq!(format_list_date(local_ms(2024, 2, 3, 12, 0), now), "2024/2/3");
}

#[test]
fn formats_the_full_date_used_in_the_editor() {
    assert_eq!(
        format_full_date(local_ms(2026, 1, 9, 7, 4)),
        "2026年1月9日 07:04"
    );
}

#[test]
fn counts_cjk_characters_and_latin_words() {
    assert_eq!(count_words("你好，world!"), 3);
    assert_eq!(count_words("   "), 0);
}

#[test]
fn strips_rich_text_down_to_readable_plain_text() {
    let html = "<p>第一条</p><ul><li>项目 A</li><li>项目 B</li></ul><p><strong>结尾</strong></p>";
    let text = strip_html(html);
    assert!(text.contains("第一条"));
    assert!(text.contains("项目 A"));
    assert!(text.contains("结尾"));
    assert!(!text.contains('<'));
}

#[test]
fn normalizes_data_restoring_missing_folders_and_settings() {
    let raw: NotebookData = serde_json::from_value(json!({
        "version": 1,
        "folders": [],
        "notes": [{
            "id": "note-1",
            "folderId": "missing",
            "title": "标题",
            "content": "",
            "text": "",
            "pinned": false,
            "createdAt": 1,
            "updatedAt": 1,
            "deletedAt": null
        }],
        "settings": {}
    }))
    .expect("settings deserialize leniently");

    let normalized = normalize_data(raw, 1_000);
    assert_eq!(normalized.folders.len(), 1);
    assert_eq!(normalized.notes[0].folder_id, normalized.folders[0].id);
    let settings = normalized.settings;
    assert_eq!(settings, NotebookSettings::default());
}
