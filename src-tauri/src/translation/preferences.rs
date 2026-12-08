use crate::model::WindowPositionMode;
use crate::shortcuts::{self, KeyBinding, TranslationShortcuts};
use serde::{Deserialize, Serialize};

use super::{engine_available, known_language, languages, supports_language, STRATEGY_VERSION};

const fn default_true() -> bool {
    true
}

const fn default_translation_window_position_mode() -> WindowPositionMode {
    WindowPositionMode::Center
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyScopes {
    #[serde(default = "default_true")]
    pub translation: bool,
    #[serde(default = "default_true")]
    pub link_preview: bool,
}

impl Default for ProxyScopes {
    fn default() -> Self {
        Self {
            translation: true,
            link_preview: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub engine: String,
    #[serde(default = "default_true")]
    pub auto_fallback: bool,
    pub source_language: String,
    pub primary_language: String,
    pub secondary_language: String,
    pub proxy_url: String,
    pub proxy_enabled: bool,
    #[serde(default)]
    pub proxy_scopes: ProxyScopes,
    #[serde(default = "default_true")]
    pub quick_translate_enabled: bool,
    #[serde(default = "default_true")]
    pub screenshot_translate_enabled: bool,
    #[serde(default = "default_true")]
    pub autofill_selected_text: bool,
    #[serde(default = "default_translation_window_position_mode")]
    pub window_position_mode: WindowPositionMode,
    #[serde(default)]
    pub disabled_shortcuts: Vec<shortcuts::ShortcutAction>,
    pub shortcuts: TranslationShortcuts,
}

fn fallback_secondary_language(primary: &str) -> &'static str {
    if primary == "zh-CN" {
        "en"
    } else {
        "zh-CN"
    }
}

impl Preferences {
    pub fn defaults(primary: &str) -> Self {
        Self {
            engine: "edge".into(),
            auto_fallback: true,
            source_language: "auto".into(),
            primary_language: "en".into(),
            secondary_language: "zh-CN".into(),
            proxy_url: String::new(),
            proxy_enabled: false,
            proxy_scopes: ProxyScopes::default(),
            quick_translate_enabled: true,
            screenshot_translate_enabled: true,
            autofill_selected_text: true,
            window_position_mode: WindowPositionMode::Center,
            disabled_shortcuts: Vec::new(),
            shortcuts: TranslationShortcuts::defaults(primary),
        }
    }

    pub fn from_store(read: impl Fn(&str) -> Option<String>, primary: &str) -> Self {
        let mut preferences = Self::defaults(primary);
        if let Some(engine) = read("translation_engine") {
            if !languages(&engine).is_empty() {
                preferences.engine = engine;
            }
        }
        if let Some(enabled) = read("translation_auto_fallback") {
            preferences.auto_fallback = enabled != "false";
        }
        if let Some(source) = read("translation_source") {
            if source == "auto" || known_language(&source, true) {
                preferences.source_language = source;
            }
        }
        if let Some(primary_language) = read("translation_primary") {
            if known_language(&primary_language, false) {
                preferences.primary_language = primary_language;
            }
        }
        if let Some(secondary) = read("translation_secondary") {
            if known_language(&secondary, false) {
                preferences.secondary_language = secondary;
            }
        }
        if preferences.secondary_language == preferences.primary_language {
            preferences.secondary_language =
                fallback_secondary_language(&preferences.primary_language).into();
        }
        let stored_proxy = read("translation_proxy_url").unwrap_or_default();
        let stored_proxy = stored_proxy.trim();
        if stored_proxy.chars().count() <= 2_048 && !proxy_contains_credentials(stored_proxy) {
            preferences.proxy_url = stored_proxy.to_string();
        }
        if read("translation_proxy_enabled").as_deref() == Some("true")
            && !proxy_contains_credentials(stored_proxy)
        {
            preferences.proxy_enabled = true;
        }
        if let Some(scopes) = read("translation_proxy_scopes")
            .and_then(|value| serde_json::from_str::<ProxyScopes>(&value).ok())
        {
            preferences.proxy_scopes = scopes;
        }
        if let Some(disabled) = read("translation_disabled_shortcuts")
            .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
        {
            preferences.disabled_shortcuts = disabled
                .iter()
                .filter_map(|action| shortcuts::ShortcutAction::parse(action).ok())
                .collect();
        }
        let (quick_translate_enabled, autofill_selected_text) =
            shortcuts::resolve_quick_translate_state(&read, &preferences.disabled_shortcuts);
        preferences.quick_translate_enabled = quick_translate_enabled;
        if let Some(enabled) = read("translation_screenshot_translate_enabled") {
            preferences.screenshot_translate_enabled = enabled != "false";
        }
        preferences.autofill_selected_text = autofill_selected_text;
        preferences.window_position_mode = WindowPositionMode::parse_with_default(
            read("translation_window_position_mode").as_deref(),
            WindowPositionMode::Center,
        );
        // Fixed window shortcuts are always enabled; OpenTranslation uses quick_translate_enabled.
        preferences.disabled_shortcuts.clear();
        preferences.shortcuts = TranslationShortcuts::from_store(read, primary);
        preferences
    }

    pub fn apply(&mut self, patch: PreferencePatch) -> Result<bool, String> {
        let mut engine_changed = false;
        if let Some(engine) = patch.engine {
            if !engine_available(&engine) {
                return Err("invalid_argument".into());
            }
            engine_changed = self.engine != engine;
            self.engine = engine;
        }
        if let Some(auto_fallback) = patch.auto_fallback {
            self.auto_fallback = auto_fallback;
        }
        if let Some(source) = patch.source_language {
            if source != "auto" && !supports_language(&self.engine, &source, true) {
                return Err("invalid_argument".into());
            }
            self.source_language = source;
        }
        match (patch.primary_language, patch.secondary_language) {
            (Some(primary), Some(secondary)) => {
                if primary == secondary
                    || !supports_language(&self.engine, &primary, false)
                    || !supports_language(&self.engine, &secondary, false)
                {
                    return Err("invalid_argument".into());
                }
                self.primary_language = primary;
                self.secondary_language = secondary;
            }
            (Some(primary), None) => {
                if !supports_language(&self.engine, &primary, false) {
                    return Err("invalid_argument".into());
                }
                if primary == self.secondary_language {
                    self.secondary_language =
                        std::mem::replace(&mut self.primary_language, primary);
                } else {
                    self.primary_language = primary;
                }
            }
            (None, Some(secondary)) => {
                if !supports_language(&self.engine, &secondary, false) {
                    return Err("invalid_argument".into());
                }
                if secondary == self.primary_language {
                    self.primary_language =
                        std::mem::replace(&mut self.secondary_language, secondary);
                } else {
                    self.secondary_language = secondary;
                }
            }
            (None, None) => {}
        }
        if patch.proxy_url.is_some() || patch.proxy_enabled.is_some() {
            let url = patch
                .proxy_url
                .as_deref()
                .map(str::trim)
                .unwrap_or(&self.proxy_url);
            let enabled = patch.proxy_enabled.unwrap_or(self.proxy_enabled);
            if enabled || (patch.proxy_url.is_some() && !url.is_empty()) {
                if proxy_contains_credentials(url) {
                    return Err("proxy_credentials".into());
                }
                if url.chars().count() > 2_048 || configured_proxy(url, true).is_err() {
                    return Err("proxy_url".into());
                }
            }
            self.proxy_url = url.to_string();
            self.proxy_enabled = enabled;
        }
        if let Some(scopes) = patch.proxy_scopes {
            self.proxy_scopes = scopes;
        }
        if let Some(enabled) = patch.quick_translate_enabled {
            self.quick_translate_enabled = enabled;
        }
        if let Some(enabled) = patch.screenshot_translate_enabled {
            self.screenshot_translate_enabled = enabled;
        }
        if let Some(enabled) = patch.autofill_selected_text {
            self.autofill_selected_text = enabled;
        }
        if let Some(mode) = patch.window_position_mode {
            self.window_position_mode = mode;
        }
        Ok(engine_changed)
    }

    pub fn set_shortcut(
        &mut self,
        action: &str,
        binding: Option<KeyBinding>,
        clipboard: Option<&KeyBinding>,
    ) -> Result<(), String> {
        let action = shortcuts::ShortcutAction::parse(action)?;
        self.shortcuts = shortcuts::assign_shortcut(&self.shortcuts, action, binding, clipboard)?;
        Ok(())
    }

    pub fn global_binding(&self, action: shortcuts::ShortcutAction) -> Option<&KeyBinding> {
        match action {
            shortcuts::ShortcutAction::OpenTranslation if self.quick_translate_enabled => {
                self.shortcuts.get(action)
            }
            shortcuts::ShortcutAction::ScreenshotTranslation
                if self.screenshot_translate_enabled =>
            {
                self.shortcuts.get(action)
            }
            _ => None,
        }
    }

    pub fn set_shortcut_enabled(&mut self, action: &str, enabled: bool) -> Result<(), String> {
        let action = shortcuts::ShortcutAction::parse(action)?;
        if !action.is_customizable() {
            return Err("invalid_argument".into());
        }
        match action {
            shortcuts::ShortcutAction::OpenTranslation => self.quick_translate_enabled = enabled,
            shortcuts::ShortcutAction::ScreenshotTranslation => {
                self.screenshot_translate_enabled = enabled;
            }
            _ => return Err("invalid_argument".into()),
        }
        Ok(())
    }

    pub fn entries(&self) -> Vec<(&'static str, String)> {
        vec![
            ("translation_engine", self.engine.clone()),
            (
                "translation_auto_fallback",
                if self.auto_fallback { "true" } else { "false" }.into(),
            ),
            ("translation_source", self.source_language.clone()),
            ("translation_primary", self.primary_language.clone()),
            ("translation_secondary", self.secondary_language.clone()),
            ("translation_proxy_url", self.proxy_url.clone()),
            (
                "translation_proxy_enabled",
                if self.proxy_enabled { "true" } else { "false" }.into(),
            ),
            (
                "translation_proxy_scopes",
                serde_json::to_string(&self.proxy_scopes)
                    .unwrap_or_else(|_| r#"{"translation":true,"linkPreview":true}"#.into()),
            ),
            (
                "translation_quick_translate_enabled",
                if self.quick_translate_enabled {
                    "true"
                } else {
                    "false"
                }
                .into(),
            ),
            (
                "translation_screenshot_translate_enabled",
                if self.screenshot_translate_enabled {
                    "true"
                } else {
                    "false"
                }
                .into(),
            ),
            (
                "translation_autofill_selected_text",
                if self.autofill_selected_text {
                    "true"
                } else {
                    "false"
                }
                .into(),
            ),
            (
                "translation_window_position_mode",
                self.window_position_mode.as_str().into(),
            ),
            (
                "translation_disabled_shortcuts",
                serde_json::to_string(&self.disabled_shortcuts).unwrap_or_else(|_| "[]".into()),
            ),
            (
                "translation_shortcuts",
                serde_json::to_string(&self.shortcuts).unwrap_or_else(|_| "{}".into()),
            ),
        ]
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferencePatch {
    pub engine: Option<String>,
    pub auto_fallback: Option<bool>,
    pub source_language: Option<String>,
    pub primary_language: Option<String>,
    pub secondary_language: Option<String>,
    pub proxy_url: Option<String>,
    pub proxy_enabled: Option<bool>,
    pub proxy_scopes: Option<ProxyScopes>,
    pub quick_translate_enabled: Option<bool>,
    pub screenshot_translate_enabled: Option<bool>,
    pub autofill_selected_text: Option<bool>,
    pub window_position_mode: Option<WindowPositionMode>,
}

pub fn reusable_results(
    engine: &str,
    text: &str,
    source: &str,
    targets: &[String],
    previous: Option<&crate::model::TranslationOutput>,
    refresh_target: Option<usize>,
) -> Vec<Option<String>> {
    targets
        .iter()
        .enumerate()
        .map(|(index, target)| {
            previous
                .filter(|_| refresh_target.is_some_and(|changed| changed < 2 && index != changed))
                .filter(|record| record.text == text)
                .filter(|record| {
                    let metadata = &record.translation;
                    metadata
                        .target_engines
                        .get(index)
                        .unwrap_or(&metadata.engine)
                        == engine
                        && metadata.requested_source == source
                        && metadata.strategy_version == STRATEGY_VERSION
                })
                .filter(|record| record.target_languages.get(index) == Some(target))
                .and_then(|record| record.translations.get(index))
                .cloned()
        })
        .collect()
}

pub fn proxy_contains_credentials(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(rest))
        .is_some_and(|authority| authority.contains('@'))
    {
        return true;
    }
    reqwest::Url::parse(trimmed)
        .is_ok_and(|parsed| !parsed.username().is_empty() || parsed.password().is_some())
}

pub fn configured_proxy(url: &str, enabled: bool) -> Result<Option<reqwest::Proxy>, String> {
    if !enabled {
        return Ok(None);
    }
    let url = url.trim();
    if proxy_contains_credentials(url) {
        return Err("Proxy URLs cannot include a username or password.".into());
    }
    if url.is_empty() {
        return Err("Enter a valid HTTP, HTTPS, or SOCKS5 proxy URL.".into());
    }
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| "Enter a valid HTTP, HTTPS, or SOCKS5 proxy URL.".to_string())?;
    let path_ok = parsed.path().is_empty() || parsed.path() == "/";
    if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h")
        || parsed.host_str().is_none_or(str::is_empty)
        || !path_ok
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("Enter a valid HTTP, HTTPS, or SOCKS5 proxy URL.".into());
    }
    reqwest::Proxy::all(parsed)
        .map(Some)
        .map_err(|_| "Enter a valid HTTP, HTTPS, or SOCKS5 proxy URL.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_launch_binding_and_disabled_state_migrate_to_quick_translate() {
        use shortcuts::ShortcutAction::OpenTranslation;
        let mut legacy = serde_json::to_value(TranslationShortcuts::defaults("meta")).unwrap();
        legacy.as_object_mut().unwrap().remove("openTranslation");
        legacy["selection"] = serde_json::to_value(KeyBinding::new("F7", &[])).unwrap();
        let mut preferences = Preferences::from_store(
            |key| match key {
                "translation_shortcuts" => Some(legacy.to_string()),
                "translation_selection_enabled" => Some("false".into()),
                "translation_disabled_shortcuts" => {
                    Some(r#"["actions","copyPrimary","pin"]"#.into())
                }
                _ => None,
            },
            "meta",
        );
        assert_eq!(
            preferences.shortcuts.get(OpenTranslation),
            Some(&KeyBinding::new("F7", &[]))
        );
        assert!(!preferences.quick_translate_enabled);
        assert!(!preferences.autofill_selected_text);
        assert_eq!(preferences.global_binding(OpenTranslation), None);
        assert!(preferences.disabled_shortcuts.is_empty());
        preferences
            .set_shortcut_enabled("openTranslation", true)
            .unwrap();
        assert!(preferences.quick_translate_enabled);
        assert_eq!(
            preferences.global_binding(OpenTranslation),
            Some(&KeyBinding::new("F7", &[]))
        );
        preferences
            .set_shortcut("openTranslation", None, None)
            .unwrap();
        let prefs = preferences.entries();
        let restored = Preferences::from_store(
            |key| {
                prefs
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.clone())
            },
            "meta",
        );
        assert_eq!(restored.shortcuts.get(OpenTranslation), None);
        assert!(restored.quick_translate_enabled);
        assert!(!restored.autofill_selected_text);

        // Legacy user who disabled selection autofill while keeping Open Translation enabled.
        let with_open = serde_json::json!({
            "openTranslation": KeyBinding::new("F8", &[]),
            "selection": KeyBinding::new("F7", &[]),
            "pin": KeyBinding::new("KeyP", &["meta"])
        });
        let migrated = Preferences::from_store(
            |key| match key {
                "translation_shortcuts" => Some(with_open.to_string()),
                "translation_selection_enabled" => Some("false".into()),
                _ => None,
            },
            "meta",
        );
        assert!(migrated.quick_translate_enabled);
        assert!(!migrated.autofill_selected_text);
        assert_eq!(
            migrated.shortcuts.get(OpenTranslation),
            Some(&KeyBinding::new("F8", &[]))
        );
    }

    #[test]
    fn disabled_shortcuts_and_quick_translate_settings_round_trip() {
        let mut preferences = Preferences::defaults("meta");
        assert_eq!(preferences.window_position_mode, WindowPositionMode::Center);
        let bindings = preferences.shortcuts.clone();
        assert_eq!(
            preferences.set_shortcut_enabled("pin", false),
            Err("invalid_argument".into())
        );
        preferences
            .set_shortcut_enabled("openTranslation", false)
            .unwrap();
        preferences
            .apply(PreferencePatch {
                autofill_selected_text: Some(false),
                window_position_mode: Some(WindowPositionMode::Cursor),
                ..PreferencePatch::default()
            })
            .unwrap();
        let entries = preferences.entries();
        let loaded = Preferences::from_store(
            |key| {
                entries
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.clone())
            },
            "meta",
        );
        assert_eq!(loaded, preferences);
        assert_eq!(loaded.window_position_mode, WindowPositionMode::Cursor);
        assert!(loaded.disabled_shortcuts.is_empty());
        assert!(!loaded.quick_translate_enabled);
        assert!(!loaded.autofill_selected_text);
        assert_eq!(loaded.shortcuts, bindings);
    }

    #[test]
    fn secondary_language_rejects_none_recovers_legacy_none_and_swaps_on_duplicate() {
        let legacy_en = Preferences::from_store(
            |key| match key {
                "translation_primary" => Some("en".into()),
                "translation_secondary" => Some("none".into()),
                _ => None,
            },
            "meta",
        );
        assert_eq!(legacy_en.primary_language, "en");
        assert_eq!(legacy_en.secondary_language, "zh-CN");

        let legacy_zh = Preferences::from_store(
            |key| match key {
                "translation_primary" => Some("zh-CN".into()),
                "translation_secondary" => Some("none".into()),
                _ => None,
            },
            "meta",
        );
        assert_eq!(legacy_zh.primary_language, "zh-CN");
        assert_eq!(legacy_zh.secondary_language, "en");

        let mut prefs = Preferences::defaults("meta");
        assert!(prefs
            .apply(PreferencePatch {
                secondary_language: Some("none".into()),
                ..Default::default()
            })
            .is_err());

        prefs
            .apply(PreferencePatch {
                primary_language: Some("zh-CN".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(prefs.primary_language, "zh-CN");
        assert_eq!(prefs.secondary_language, "en");

        prefs
            .apply(PreferencePatch {
                secondary_language: Some("zh-CN".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(prefs.primary_language, "en");
        assert_eq!(prefs.secondary_language, "zh-CN");

        assert!(prefs
            .apply(PreferencePatch {
                primary_language: Some("ja".into()),
                secondary_language: Some("ja".into()),
                ..Default::default()
            })
            .is_err());
    }

    #[test]
    fn proxy_accepts_http_https_and_socks5_urls_and_rejects_other_forms() {
        assert!(configured_proxy("http://127.0.0.1:7890", true).is_ok());
        assert!(configured_proxy("https://proxy.example.com:8443", true).is_ok());
        assert!(configured_proxy("socks5://127.0.0.1:1080", true).is_ok());
        assert!(configured_proxy("socks5h://127.0.0.1:1080", true).is_ok());
        assert!(configured_proxy("http://proxy.example.com:8080", false)
            .unwrap()
            .is_none());
        assert!(configured_proxy("https://user:pass@proxy.example.com:8443", true).is_err());
        assert!(configured_proxy("ftp://127.0.0.1:21", true).is_err());
        assert!(configured_proxy("http://proxy.example.com/path", true).is_err());
        assert!(configured_proxy("http://proxy.example.com:8080?x=1", true).is_err());
        assert!(configured_proxy("", true).is_err());
    }

    #[test]
    fn proxy_preferences_reject_invalid_changes_and_persist_proxy_scopes() {
        let mut preferences = Preferences::defaults("meta");
        assert_eq!(
            preferences.proxy_scopes,
            ProxyScopes {
                translation: true,
                link_preview: true,
            }
        );
        let patch = |url: Option<&str>, enabled| PreferencePatch {
            proxy_url: url.map(str::to_string),
            proxy_enabled: enabled,
            ..PreferencePatch::default()
        };
        assert_eq!(
            preferences.apply(patch(None, Some(true))),
            Err("proxy_url".into())
        );
        assert_eq!(
            preferences.apply(patch(Some("ftp://127.0.0.1:21"), None)),
            Err("proxy_url".into())
        );
        assert!(preferences.proxy_url.is_empty());
        assert!(!preferences.proxy_enabled);
        preferences
            .apply(patch(Some("socks5://127.0.0.1:1080"), Some(true)))
            .unwrap();
        assert_eq!(preferences.proxy_url, "socks5://127.0.0.1:1080");
        assert!(preferences.proxy_enabled);
        preferences
            .apply(patch(Some(" https://proxy.example.com:8443 "), Some(true)))
            .unwrap();
        preferences
            .apply(PreferencePatch {
                proxy_scopes: Some(ProxyScopes {
                    translation: true,
                    link_preview: false,
                }),
                ..PreferencePatch::default()
            })
            .unwrap();
        let entries = preferences.entries();
        let reloaded = Preferences::from_store(
            |key| {
                entries
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.clone())
            },
            "meta",
        );
        assert_eq!(
            reloaded.proxy_scopes,
            ProxyScopes {
                translation: true,
                link_preview: false,
            }
        );
        for url in [
            "",
            "http://proxy.example.com/path",
            "http://proxy.example.com?query",
        ] {
            assert_eq!(
                preferences.apply(patch(Some(url), None)),
                Err("proxy_url".into())
            );
        }
        assert_eq!(
            preferences.apply(patch(Some("http://user:pass@127.0.0.1:7890"), None)),
            Err("proxy_credentials".into())
        );
        assert_eq!(preferences.proxy_url, "https://proxy.example.com:8443");
        assert!(preferences.proxy_enabled);
        preferences.proxy_url = "legacy-invalid".into();
        preferences.apply(patch(None, Some(false))).unwrap();
        preferences.apply(patch(Some(""), None)).unwrap();
        assert!(!preferences.proxy_enabled);
        assert!(preferences.proxy_url.is_empty());
    }

    #[test]
    fn stored_preferences_keep_valid_values_and_ignore_corrupt_ones() {
        let primary = "meta";
        let defaults = Preferences::defaults(primary);
        assert_eq!(defaults.engine, "edge");
        assert!(defaults.auto_fallback);
        assert!(defaults.quick_translate_enabled);
        assert!(defaults.autofill_selected_text);
        assert_eq!(
            defaults.shortcuts.open_translation.as_ref().unwrap().code,
            "KeyT"
        );
        let mut stored = defaults;
        stored.engine = "google".into();
        stored.auto_fallback = false;
        stored.primary_language = "de".into();
        let entries = stored.entries();
        let read = |key: &str| {
            entries
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.clone())
        };
        let reloaded = Preferences::from_store(read, primary);
        assert_eq!(reloaded.primary_language, "de");
        assert!(!reloaded.auto_fallback);
        // Apple extended languages (e.g. zh-HK) survive store round-trip even before runtime warm.
        let zh_hk = Preferences::from_store(
            |key| match key {
                "translation_engine" => Some("apple".into()),
                "translation_primary" => Some("zh-HK".into()),
                _ => None,
            },
            primary,
        );
        assert_eq!(zh_hk.engine, "apple");
        assert_eq!(zh_hk.primary_language, "zh-HK");

        let mut corrupt = stored.clone();
        assert!(corrupt
            .apply(PreferencePatch {
                engine: Some("deepl".into()),
                ..PreferencePatch::default()
            })
            .is_err());
        assert_eq!(corrupt.engine, "google");
        assert!(corrupt.set_shortcut("translate", None, None).is_err());
        assert_eq!(
            corrupt.set_shortcut("focusSearch", None, None),
            Err("invalid_argument".into())
        );
        assert_eq!(
            corrupt.shortcuts.focus_search,
            Some(crate::shortcuts::KeyBinding::new("KeyF", &["meta"]))
        );
        assert!(corrupt
            .set_shortcut(
                "openTranslation",
                Some(crate::shortcuts::KeyBinding::new("KeyF", &["meta"])),
                None,
            )
            .is_err());
        corrupt.set_shortcut("openTranslation", None, None).unwrap();
        assert_eq!(corrupt.shortcuts.open_translation, None);
        assert!(corrupt
            .apply(PreferencePatch {
                proxy_url: Some("http://user:pass@127.0.0.1:7890".into()),
                ..PreferencePatch::default()
            })
            .is_err());
        assert!(!corrupt.proxy_url.contains('@'));
        let secret = [
            (
                "translation_proxy_url",
                "http://user:pass@127.0.0.1:7890".to_string(),
            ),
            ("translation_proxy_enabled", "true".to_string()),
        ];
        let loaded = Preferences::from_store(
            |key| {
                secret
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.clone())
            },
            primary,
        );
        assert!(loaded.proxy_url.is_empty());
        assert!(!loaded.proxy_enabled);
    }

    #[test]
    fn language_switch_reuses_only_unchanged_columns() {
        let record = crate::model::TranslationOutput {
            id: "previous".into(),
            text: "Synthetic".into(),
            source_language: "auto".into(),
            target_languages: vec!["en".into(), "zh-CN".into()],
            translations: vec!["English".into(), "Chinese".into()],
            translation: crate::model::TranslationMetadata {
                requested_source: "auto".into(),
                engine: "edge".into(),
                target_engines: Vec::new(),
                strategy_version: STRATEGY_VERSION,
                detections: Vec::new(),
            },
        };
        assert_eq!(
            reusable_results(
                "edge",
                "Synthetic",
                "auto",
                &record.target_languages,
                Some(&record),
                Some(0)
            ),
            vec![None, Some("Chinese".into())]
        );
        assert_eq!(
            reusable_results(
                "edge",
                "Synthetic",
                "auto",
                &record.target_languages,
                Some(&record),
                None
            ),
            vec![None, None]
        );
        let targets = vec!["de".into(), "zh-CN".into()];
        assert_eq!(
            reusable_results(
                "edge",
                "Synthetic",
                "auto",
                &targets,
                Some(&record),
                Some(0)
            ),
            vec![None, Some("Chinese".into())]
        );
        assert_eq!(
            reusable_results("edge", "Synthetic", "de", &targets, Some(&record), Some(0)),
            vec![None, None]
        );
        assert_eq!(
            reusable_results("edge", "Edited", "auto", &targets, Some(&record), Some(0)),
            vec![None, None]
        );
        assert_eq!(
            reusable_results("edge", "Synthetic", "auto", &targets, None, Some(0)),
            vec![None, None]
        );
        assert_eq!(
            reusable_results(
                "edge",
                "Synthetic",
                "auto",
                &["en".into()],
                Some(&record),
                Some(1)
            ),
            vec![Some("English".into())]
        );
        assert_eq!(
            reusable_results(
                "edge",
                "Synthetic",
                "auto",
                &["en".into(), "fr".into()],
                Some(&record),
                Some(1)
            ),
            vec![Some("English".into()), None]
        );
    }

    #[test]
    fn reuse_requires_current_engine_request_mode_and_strategy() {
        let mut record: crate::model::TranslationOutput = serde_json::from_value(serde_json::json!({
            "id":"synthetic","text":"text","sourceLanguage":"en","targetLanguages":["en","zh-CN"],
            "translations":["text","文本"],
            "translation":{"requestedSource":"auto","engine":"edge","strategyVersion":1,"detections":[]}
        })).unwrap();
        assert_eq!(
            reusable_results(
                "edge",
                "text",
                "auto",
                &record.target_languages,
                Some(&record),
                Some(1)
            ),
            [Some("text".into()), None]
        );
        assert_eq!(
            reusable_results(
                "google",
                "text",
                "auto",
                &record.target_languages,
                Some(&record),
                Some(1)
            ),
            [None, None]
        );
        assert_eq!(
            reusable_results(
                "edge",
                "text",
                "en",
                &record.target_languages,
                Some(&record),
                Some(1)
            ),
            [None, None]
        );
        assert_eq!(
            reusable_results(
                "edge",
                "text",
                "auto",
                &record.target_languages,
                Some(&record),
                Some(99)
            ),
            [None, None]
        );
        record.translation.strategy_version = 0;
        assert_eq!(
            reusable_results(
                "edge",
                "text",
                "auto",
                &record.target_languages,
                Some(&record),
                Some(1)
            ),
            [None, None]
        );
    }

    #[test]
    fn screenshot_translate_enabled_round_trips_and_gates_global_binding() {
        use crate::shortcuts::ShortcutAction::{OpenTranslation, ScreenshotTranslation};

        let mut prefs = Preferences::defaults("meta");
        assert!(prefs.screenshot_translate_enabled);
        assert_eq!(
            prefs.global_binding(ScreenshotTranslation),
            Some(&KeyBinding::new("KeyS", &["alt"]))
        );
        prefs
            .set_shortcut_enabled("screenshotTranslation", false)
            .unwrap();
        assert!(!prefs.screenshot_translate_enabled);
        assert!(prefs.quick_translate_enabled);
        assert_eq!(prefs.global_binding(ScreenshotTranslation), None);
        assert!(prefs.global_binding(OpenTranslation).is_some());

        let stored: std::collections::HashMap<String, String> = prefs
            .entries()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        let loaded = Preferences::from_store(|key| stored.get(key).cloned(), "meta");
        assert!(!loaded.screenshot_translate_enabled);
        assert!(loaded.quick_translate_enabled);
    }
}
