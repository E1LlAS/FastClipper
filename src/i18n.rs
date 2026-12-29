//! Language for the desktop UI, independent of speech recognition and export.
//! Only pass application labels to t(). Format with tf! before interpolating
//! user text, so a title, subtitle, filename or account name stays verbatim.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;
#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Language {
    #[default]
    Ru,
    En,
}

#[cfg(not(test))]
static ENGLISH: AtomicBool = AtomicBool::new(false);

// Each unit test can exercise a different locale without interfering with other tests.
#[cfg(test)]
thread_local! { static ENGLISH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

pub(crate) fn set(language: Language) {
    #[cfg(not(test))]
    ENGLISH.store(language == Language::En, Ordering::Relaxed);
    #[cfg(test)]
    ENGLISH.set(language == Language::En);
}

#[inline]
pub(crate) fn english() -> bool {
    #[cfg(not(test))]
    return ENGLISH.load(Ordering::Relaxed);
    #[cfg(test)]
    return ENGLISH.get();
}

static CATALOG: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("i18n/en.json")).expect("invalid UI catalog")
});

/// Translate an entire control label. Keep action ids and icons language-neutral.
pub(crate) fn t(key: &str) -> &str {
    if !english() || key.is_ascii() {
        return key;
    }
    english_label(key)
}

/// Read a known application's catalog entry, independent of the UI locale.
pub(crate) fn english_label(key: &str) -> &str {
    CATALOG.get(key).map_or(key, String::as_str)
}

/// Region names double as keys for webcam tracking and saved layouts.
pub(crate) fn region_label(name: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    match name {
        "Камера" | "Игра" => Cow::Borrowed(t(name)),
        _ if english() => {
            if let Some(number) = name.strip_prefix("Камера ")
                && number.parse::<u32>().is_ok()
            {
                return Cow::Owned(crate::tf!("Камера {}", number));
            }
            Cow::Borrowed(name)
        }
        _ => Cow::Borrowed(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Config;

    #[test]
    fn old_profiles_stay_russian_and_language_roundtrips() {
        let mut cfg: Config = serde_json::from_str(r#"{"theme":"oled"}"#).unwrap();
        assert_eq!(cfg.ui_language, Language::Ru);
        cfg.ui_language = Language::En;
        let json = serde_json::to_value(&cfg).unwrap();
        assert_eq!(json["ui_language"], "en");
        let loaded: Config = serde_json::from_value(json).unwrap();
        assert_eq!(loaded.ui_language, Language::En);
        assert_eq!(loaded.theme, "oled");
    }

    #[test]
    fn language_changes_labels_while_preserving_values() {
        let time = "Настройки 17:20";
        assert_eq!(t("Настройки"), "Настройки");
        set(Language::En);
        assert_eq!(t("Настройки"), "Settings");
        assert_eq!(t("Мой клип · Настройки"), "Мой клип · Настройки");
        assert_eq!(crate::tf!("Осталось: {time}"), "Time left: Настройки 17:20");
        set(Language::Ru);
        assert_eq!(crate::tf!("Осталось: {time}"), "Осталось: Настройки 17:20");
    }
}
