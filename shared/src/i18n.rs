//! Shared extensible language registry and translation fallback helpers for Harmonia clients.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageSpec {
    pub code: &'static str,
    pub native_name: &'static str,
    pub english_name: &'static str,
    pub is_default: bool,
}

/// Central extensible list of supported interface languages shared across Desktop and Android.
pub const SUPPORTED_LANGUAGES: &[LanguageSpec] = &[
    LanguageSpec {
        code: "ru",
        native_name: "Русский",
        english_name: "Russian",
        is_default: true,
    },
    LanguageSpec {
        code: "en",
        native_name: "English",
        english_name: "English",
        is_default: false,
    },
];

pub fn find_supported_language(raw: &str) -> Option<&'static LanguageSpec> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    SUPPORTED_LANGUAGES.iter().find(|lang| {
        normalized == lang.code
            || normalized.starts_with(&format!("{}-", lang.code))
            || normalized.starts_with(&format!("{}_", lang.code))
    })
}

pub fn default_language() -> &'static LanguageSpec {
    SUPPORTED_LANGUAGES
        .iter()
        .find(|l| l.is_default)
        .unwrap_or(&SUPPORTED_LANGUAGES[0])
}

/// Resolves an arbitrary language code to a registered supported language code, falling back cleanly to default (`ru`).
pub fn resolve_language_code(raw: Option<&str>) -> &'static str {
    raw.and_then(find_supported_language)
        .map(|l| l.code)
        .unwrap_or_else(|| default_language().code)
}

/// Resolves a localized string entry with safe non-empty fallback when a translation is missing.
pub fn resolve_translation_with_fallback<'a>(primary: &'a str, fallback: &'a str) -> &'a str {
    if primary.trim().is_empty() {
        fallback
    } else {
        primary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_registry_and_fallback_work() {
        assert_eq!(SUPPORTED_LANGUAGES.len(), 2);
        assert_eq!(default_language().code, "ru");
        assert_eq!(resolve_language_code(Some("en-US")), "en");
        assert_eq!(resolve_language_code(Some("ru_RU")), "ru");
        assert_eq!(resolve_language_code(Some("fr")), "ru");
        assert_eq!(resolve_language_code(None), "ru");
        assert_eq!(
            resolve_translation_with_fallback("", "Fallback"),
            "Fallback"
        );
        assert_eq!(
            resolve_translation_with_fallback("Готово", "Ready"),
            "Готово"
        );
    }
}
