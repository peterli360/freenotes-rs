//! Settings validation mirroring `src/shared/settings.ts`.

use serde_json::Value;

use crate::model::{FontFamily, NotebookSettings, SortDirection, SortKey, ThemePreference};

pub const FONT_FAMILIES: [FontFamily; 3] = [FontFamily::System, FontFamily::Serif, FontFamily::Mono];
pub const FONT_SIZES: [i64; 5] = [11, 13, 14, 15, 16];

pub const DEFAULT_SETTINGS: NotebookSettings = NotebookSettings {
    theme: ThemePreference::System,
    sort_by: SortKey::UpdatedAt,
    sort_dir: SortDirection::Desc,
    font_family: FontFamily::System,
    font_size: 14,
};

/// Validate an arbitrary JSON value as settings, replacing anything unknown
/// with the default value. Matches `normalizeSettings` in the original app.
pub fn normalize_settings(raw: &Value) -> NotebookSettings {
    let Some(object) = raw.as_object() else {
        return DEFAULT_SETTINGS;
    };

    let as_str = |key: &str| object.get(key).and_then(Value::as_str);

    let theme = as_str("theme")
        .and_then(ThemePreference::parse)
        .unwrap_or(DEFAULT_SETTINGS.theme);
    let sort_by = as_str("sortBy")
        .and_then(SortKey::parse)
        .unwrap_or(DEFAULT_SETTINGS.sort_by);
    let sort_dir = as_str("sortDir")
        .and_then(SortDirection::parse)
        .unwrap_or(DEFAULT_SETTINGS.sort_dir);
    let font_family = as_str("fontFamily")
        .and_then(FontFamily::parse)
        .unwrap_or(DEFAULT_SETTINGS.font_family);
    let font_size = object
        .get("fontSize")
        .and_then(number_to_i64)
        .filter(|size| FONT_SIZES.contains(size))
        .unwrap_or(DEFAULT_SETTINGS.font_size);

    NotebookSettings {
        theme,
        sort_by,
        sort_dir,
        font_family,
        font_size,
    }
}

/// JS numbers are doubles: `14.0` and `14` are the same value.
fn number_to_i64(value: &Value) -> Option<i64> {
    if let Some(int) = value.as_i64() {
        return Some(int);
    }
    let float = value.as_f64()?;
    if float.fract() == 0.0 && float.is_finite() && float.abs() < 9.0e15 {
        Some(float as i64)
    } else {
        None
    }
}

/// Normalize a typed settings struct (never fails; invalid values reset).
pub fn normalize_settings_typed(settings: &NotebookSettings) -> NotebookSettings {
    let value = serde_json::to_value(settings).unwrap_or(Value::Null);
    normalize_settings(&value)
}
