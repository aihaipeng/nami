use serde::{Deserialize, Serialize};

pub const CLIPBOARD_SHORTCUT_CODE: &str = "Backquote";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutAction {
    OpenTranslation,
    ScreenshotTranslation,
    Pin,
    ShowShortcuts,
    FocusSearch,
    OpenSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutRestoreGroup {
    Global,
    Window,
    Records,
}

impl ShortcutAction {
    pub fn parse(value: &str) -> Result<Self, String> {
        Ok(match value {
            "openTranslation" => Self::OpenTranslation,
            "screenshotTranslation" => Self::ScreenshotTranslation,
            "pin" => Self::Pin,
            "showShortcuts" => Self::ShowShortcuts,
            "focusSearch" => Self::FocusSearch,
            "openSettings" => Self::OpenSettings,
            _ => return Err("invalid_argument".into()),
        })
    }

    pub fn is_global_translation(self) -> bool {
        matches!(self, Self::OpenTranslation | Self::ScreenshotTranslation)
    }

    pub fn is_global(self) -> bool {
        self.is_global_translation()
    }

    pub fn is_customizable(self) -> bool {
        matches!(self, Self::OpenTranslation | Self::ScreenshotTranslation)
    }

    fn shared_with_clipboard(self) -> bool {
        self.is_global() || is_general_window_action(self)
    }

    fn overlaps_record_action(self, record: ClipboardRecordAction) -> bool {
        self.shared_with_clipboard() || record.shared_with_translation()
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::OpenTranslation => "openTranslation",
            Self::ScreenshotTranslation => "screenshotTranslation",
            Self::Pin => "pin",
            Self::ShowShortcuts => "showShortcuts",
            Self::FocusSearch => "focusSearch",
            Self::OpenSettings => "openSettings",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyBinding {
    pub code: String,
    pub modifiers: Vec<String>,
}

impl KeyBinding {
    pub fn new(code: &str, modifiers: &[&str]) -> Self {
        Self {
            code: code.into(),
            modifiers: modifiers
                .iter()
                .map(|modifier| (*modifier).to_string())
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationShortcuts {
    #[serde(default)]
    pub open_translation: Option<KeyBinding>,
    #[serde(default)]
    pub screenshot_translation: Option<KeyBinding>,
    pub pin: Option<KeyBinding>,
    #[serde(default)]
    pub show_shortcuts: Option<KeyBinding>,
    #[serde(default)]
    pub focus_search: Option<KeyBinding>,
    #[serde(default)]
    pub open_settings: Option<KeyBinding>,
}

impl TranslationShortcuts {
    pub fn defaults(primary: &str) -> Self {
        Self {
            open_translation: Some(KeyBinding::new("F1", &[])),
            screenshot_translation: Some(KeyBinding::new("F2", &[])),
            pin: Some(KeyBinding::new("KeyP", &[primary])),
            show_shortcuts: Some(KeyBinding::new("KeyK", &[primary])),
            focus_search: Some(KeyBinding::new("KeyF", &[primary])),
            open_settings: Some(KeyBinding::new("Comma", &[primary])),
        }
    }

    pub fn from_store(read: impl Fn(&str) -> Option<String>, primary: &str) -> Self {
        let defaults = Self::defaults(primary);
        let stored = read("translation_shortcuts")
            .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok())
            .and_then(|value| {
                let shortcuts = Self::deserialize(&value).ok()?;
                Some((value, shortcuts))
            });
        let (keys, stored_shortcuts) =
            stored.unwrap_or_else(|| (serde_json::Value::Null, defaults.clone()));
        let mut shortcuts = defaults.clone();
        shortcuts.open_translation = stored_shortcuts.open_translation;
        shortcuts.screenshot_translation = stored_shortcuts.screenshot_translation;
        let legacy_selection = keys
            .get("selection")
            .and_then(|value| serde_json::from_value::<Option<KeyBinding>>(value.clone()).ok());
        if keys.get("openTranslation").is_none() {
            shortcuts.open_translation =
                legacy_selection.unwrap_or_else(|| defaults.open_translation.clone());
        } else if shortcuts.open_translation.is_none() {
            if let Some(Some(legacy)) = legacy_selection {
                shortcuts.open_translation = Some(legacy);
            }
        }
        if shortcuts.open_translation.as_ref().is_some_and(|binding| {
            normalize_binding(binding.clone()).is_err()
                || is_native_close_binding(binding)
                || validate_global_binding(binding).is_err()
                || validate_quick_paste_reservation(binding).is_err()
                || validate_fixed_builtin_reservation(binding, true).is_err()
                || translation_conflict(&shortcuts, Some(ShortcutAction::OpenTranslation), binding)
                    .is_err()
        }) {
            shortcuts.open_translation = None;
        }
        if keys.get("screenshotTranslation").is_none() {
            shortcuts.screenshot_translation = defaults.screenshot_translation;
        }
        if shortcuts
            .screenshot_translation
            .as_ref()
            .is_some_and(|binding| {
                normalize_binding(binding.clone()).is_err()
                    || is_native_close_binding(binding)
                    || validate_global_binding(binding).is_err()
                    || validate_quick_paste_reservation(binding).is_err()
                    || validate_fixed_builtin_reservation(binding, true).is_err()
                    || translation_conflict(
                        &shortcuts,
                        Some(ShortcutAction::ScreenshotTranslation),
                        binding,
                    )
                    .is_err()
            })
        {
            shortcuts.screenshot_translation = None;
        }
        shortcuts
    }

    pub fn bindings_for_record(
        &self,
        record: ClipboardRecordAction,
    ) -> impl Iterator<Item = &KeyBinding> {
        TRANSLATION_ACTIONS.into_iter().filter_map(move |action| {
            action
                .overlaps_record_action(record)
                .then(|| self.get(action))
                .flatten()
        })
    }

    pub fn conflicts_with_records(&self, records: &ClipboardRecordShortcuts) -> bool {
        TRANSLATION_ACTIONS.into_iter().any(|action| {
            self.get(action)
                .is_some_and(|key| records.conflicts_with_translation(action, key))
        })
    }

    pub fn restore_actions(
        &self,
        actions: &[ShortcutAction],
        primary: &str,
        clipboard: Option<&KeyBinding>,
    ) -> Result<Self, String> {
        let defaults = Self::defaults(primary);
        let mut next = self.clone();
        for action in actions {
            if action.is_customizable() {
                next.set(*action, None);
            } else {
                next.set(*action, defaults.get(*action).cloned());
            }
        }
        for action in actions {
            if action.is_customizable() {
                next = assign_shortcut(&next, *action, defaults.get(*action).cloned(), clipboard)?;
            }
        }
        Ok(next)
    }

    pub fn restore_group(
        &self,
        general: bool,
        primary: &str,
        clipboard: Option<&KeyBinding>,
    ) -> Result<Self, String> {
        let actions: Vec<_> = TRANSLATION_ACTIONS
            .into_iter()
            .filter(|action| is_general_window_action(*action) == general)
            .collect();
        self.restore_actions(&actions, primary, clipboard)
    }

    pub fn get(&self, action: ShortcutAction) -> Option<&KeyBinding> {
        match action {
            ShortcutAction::OpenTranslation => self.open_translation.as_ref(),
            ShortcutAction::ScreenshotTranslation => self.screenshot_translation.as_ref(),
            ShortcutAction::Pin => self.pin.as_ref(),
            ShortcutAction::ShowShortcuts => self.show_shortcuts.as_ref(),
            ShortcutAction::FocusSearch => self.focus_search.as_ref(),
            ShortcutAction::OpenSettings => self.open_settings.as_ref(),
        }
    }

    pub fn set(&mut self, action: ShortcutAction, binding: Option<KeyBinding>) {
        let slot = match action {
            ShortcutAction::OpenTranslation => &mut self.open_translation,
            ShortcutAction::ScreenshotTranslation => &mut self.screenshot_translation,
            ShortcutAction::Pin => &mut self.pin,
            ShortcutAction::ShowShortcuts => &mut self.show_shortcuts,
            ShortcutAction::FocusSearch => &mut self.focus_search,
            ShortcutAction::OpenSettings => &mut self.open_settings,
        };
        *slot = binding;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardRecordAction {
    Preview,
    Note,
    OpenTarget,
    Translate,
    Favorite,
    Pin,
    Delete,
    PastePlain,
}

impl ClipboardRecordAction {
    pub fn is_customizable(self) -> bool {
        let _ = self;
        false
    }

    pub fn shared_with_translation(self) -> bool {
        !matches!(self, Self::OpenTarget | Self::Translate | Self::PastePlain)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RecordShortcut {
    pub binding: Option<KeyBinding>,
    pub enabled: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClipboardRecordShortcuts {
    preview: RecordShortcut,
    note: RecordShortcut,
    open_target: RecordShortcut,
    translate: RecordShortcut,
    favorite: RecordShortcut,
    pin: RecordShortcut,
    delete: RecordShortcut,
    paste_plain: RecordShortcut,
}

impl Default for ClipboardRecordShortcuts {
    fn default() -> Self {
        let enabled = |code, modifiers: &[&str]| RecordShortcut {
            binding: Some(KeyBinding::new(code, modifiers)),
            enabled: true,
        };
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        Self {
            preview: enabled("Space", &[]),
            note: enabled("KeyN", &[primary]),
            open_target: enabled("KeyO", &[primary]),
            translate: enabled("KeyT", &[primary]),
            favorite: enabled("KeyD", &[primary]),
            pin: enabled("KeyI", &[primary]),
            delete: enabled("Backspace", &[primary]),
            paste_plain: enabled("Enter", &[primary]),
        }
    }
}

impl ClipboardRecordShortcuts {
    fn entries(&self) -> [(ClipboardRecordAction, &RecordShortcut); 8] {
        use ClipboardRecordAction::*;
        [
            (Preview, &self.preview),
            (Note, &self.note),
            (OpenTarget, &self.open_target),
            (Translate, &self.translate),
            (Favorite, &self.favorite),
            (Pin, &self.pin),
            (Delete, &self.delete),
            (PastePlain, &self.paste_plain),
        ]
    }

    pub fn restore_clipboard(&self) -> Result<Self, String> {
        let defaults = Self::default();
        let restored = Self {
            open_target: defaults.open_target,
            translate: defaults.translate,
            paste_plain: defaults.paste_plain,
            ..self.clone()
        };
        restored.validate_unique()?;
        Ok(restored)
    }

    fn validate_unique(&self) -> Result<(), String> {
        for (action, shortcut) in self.entries() {
            if shortcut
                .binding
                .as_ref()
                .is_some_and(|binding| self.conflicts(binding, Some(action)))
            {
                return Err("shortcut_clipboard_panel".into());
            }
        }
        Ok(())
    }

    pub fn conflicts(&self, binding: &KeyBinding, except: Option<ClipboardRecordAction>) -> bool {
        self.entries().into_iter().any(|(action, current)| {
            Some(action) != except
                && current
                    .binding
                    .as_ref()
                    .is_some_and(|current| same_binding(current, binding))
        })
    }

    pub fn conflicts_with_translation(
        &self,
        translation: ShortcutAction,
        binding: &KeyBinding,
    ) -> bool {
        self.entries().into_iter().any(|(action, shortcut)| {
            translation.overlaps_record_action(action)
                && shortcut
                    .binding
                    .as_ref()
                    .is_some_and(|key| same_binding(key, binding))
        })
    }

    pub fn set(
        &mut self,
        action: ClipboardRecordAction,
        _binding: Option<KeyBinding>,
        _enabled: Option<bool>,
        _globals: &[Option<&KeyBinding>],
    ) -> Result<(), String> {
        if !action.is_customizable() {
            return Err("invalid_argument".into());
        }
        Err("invalid_argument".into())
    }

    pub fn from_store(_value: Option<String>) -> Self {
        Self::default()
    }
}

pub fn upgrade_legacy_translate_defaults(
    records: &mut ClipboardRecordShortcuts,
    translation: &mut TranslationShortcuts,
    clipboard: Option<&KeyBinding>,
) {
    let primary = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "control"
    };
    let legacy_open = KeyBinding::new("KeyT", &[primary]);
    let next_open = KeyBinding::new("F1", &[]);
    let next_record = KeyBinding::new("KeyT", &[primary]);
    let legacy_shifted_record = if primary == "meta" {
        KeyBinding::new("KeyT", &["shift", "meta"])
    } else {
        KeyBinding::new("KeyT", &["control", "shift"])
    };
    let has_legacy_open = translation
        .open_translation
        .as_ref()
        .is_some_and(|key| same_binding(key, &legacy_open));
    let has_legacy_record = records.translate.binding.as_ref().is_some_and(|key| {
        same_binding(key, &next_record) || same_binding(key, &legacy_shifted_record)
    });
    if !(has_legacy_open && has_legacy_record) {
        return;
    }
    if !records.conflicts_with_translation(ShortcutAction::OpenTranslation, &next_open) {
        if let Ok(next) = assign_shortcut(
            translation,
            ShortcutAction::OpenTranslation,
            Some(next_open),
            clipboard,
        ) {
            *translation = next;
        }
    }
}

pub fn upgrade_legacy_pin_defaults(
    records: &mut ClipboardRecordShortcuts,
    translation: &mut TranslationShortcuts,
    clipboard: Option<&KeyBinding>,
) {
    let primary = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "control"
    };
    let old_window = KeyBinding::new("KeyP", &[primary, "shift"]);
    let next_window = KeyBinding::new("KeyP", &[primary]);
    if translation
        .pin
        .as_ref()
        .is_some_and(|key| same_binding(key, &old_window))
        && !records.conflicts_with_translation(ShortcutAction::Pin, &next_window)
        && !clipboard.is_some_and(|key| same_binding(key, &next_window))
        && translation_conflict(translation, Some(ShortcutAction::Pin), &next_window).is_ok()
    {
        translation.pin = Some(next_window);
    }
}

/// Ensures fixed window/record/builtin shortcuts never collide with persisted customizable
/// shortcuts after upgrading from older versions where those fixed keys were editable.
pub fn reconcile_fixed_shortcut_collisions(
    records: &mut ClipboardRecordShortcuts,
    translation: &mut TranslationShortcuts,
    clipboard: &mut Option<KeyBinding>,
) {
    let primary = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "control"
    };
    let default_translation = TranslationShortcuts::defaults(primary);
    let default_records = ClipboardRecordShortcuts::default();
    let default_clipboard = clipboard_binding();

    // Always enforce fixed window & fixed clipboard record bindings.
    for action in [
        ShortcutAction::Pin,
        ShortcutAction::ShowShortcuts,
        ShortcutAction::FocusSearch,
        ShortcutAction::OpenSettings,
    ] {
        translation.set(action, default_translation.get(action).cloned());
    }
    *records = default_records;

    // Heal clipboard global shortcut if it collides with fixed window/record/builtin shortcuts.
    if clipboard.as_ref().is_some_and(|binding| {
        validate_clipboard_binding(binding.clone(), translation).is_err()
            || validate_quick_paste_reservation(binding).is_err()
            || records.conflicts(binding, None)
    }) {
        *clipboard = (validate_clipboard_binding(default_clipboard.clone(), translation).is_ok()
            && !records.conflicts(&default_clipboard, None))
        .then_some(default_clipboard);
    }

    // Heal Quick Translate global shortcut if it collides with fixed shortcuts or clipboard.
    if translation
        .open_translation
        .as_ref()
        .is_some_and(|binding| {
            assign_shortcut(
                translation,
                ShortcutAction::OpenTranslation,
                Some(binding.clone()),
                clipboard.as_ref(),
            )
            .is_err()
                || records.conflicts(binding, None)
        })
    {
        let candidate = default_translation.open_translation.filter(|key| {
            assign_shortcut(
                translation,
                ShortcutAction::OpenTranslation,
                Some(key.clone()),
                clipboard.as_ref(),
            )
            .is_ok()
                && !records.conflicts(key, None)
        });
        translation.open_translation = candidate;
    }

    // Heal Screenshot Translate global shortcut if it collides with fixed shortcuts, clipboard, or Quick Translate.
    if translation
        .screenshot_translation
        .as_ref()
        .is_some_and(|binding| {
            assign_shortcut(
                translation,
                ShortcutAction::ScreenshotTranslation,
                Some(binding.clone()),
                clipboard.as_ref(),
            )
            .is_err()
                || records.conflicts(binding, None)
        })
    {
        let candidate = default_translation.screenshot_translation.filter(|key| {
            assign_shortcut(
                translation,
                ShortcutAction::ScreenshotTranslation,
                Some(key.clone()),
                clipboard.as_ref(),
            )
            .is_ok()
                && !records.conflicts(key, None)
        });
        translation.screenshot_translation = candidate;
    }
}

pub fn clipboard_binding() -> KeyBinding {
    KeyBinding::new(CLIPBOARD_SHORTCUT_CODE, &["control"])
}

pub fn normalize_binding(binding: KeyBinding) -> Result<KeyBinding, String> {
    let code = if binding.code == "NumpadEnter" {
        "Enter".to_string()
    } else {
        binding.code
    };
    if !supported_code(&code) {
        return Err("shortcut_key".into());
    }
    let mut modifiers = Vec::new();
    for name in ["control", "alt", "shift", "meta"] {
        if binding.modifiers.iter().any(|modifier| modifier == name) {
            modifiers.push(name.to_string());
        }
    }
    if modifiers.len() != binding.modifiers.len() {
        return Err("shortcut_modifier".into());
    }
    Ok(KeyBinding { code, modifiers })
}

const TRANSLATION_ACTIONS: [ShortcutAction; 6] = [
    ShortcutAction::OpenTranslation,
    ShortcutAction::ScreenshotTranslation,
    ShortcutAction::Pin,
    ShortcutAction::ShowShortcuts,
    ShortcutAction::FocusSearch,
    ShortcutAction::OpenSettings,
];

pub fn is_general_window_action(action: ShortcutAction) -> bool {
    matches!(
        action,
        ShortcutAction::Pin
            | ShortcutAction::ShowShortcuts
            | ShortcutAction::FocusSearch
            | ShortcutAction::OpenSettings
    )
}

fn translation_conflict(
    shortcuts: &TranslationShortcuts,
    except: Option<ShortcutAction>,
    binding: &KeyBinding,
) -> Result<(), String> {
    for action in TRANSLATION_ACTIONS {
        if Some(action) != except
            && shortcuts
                .get(action)
                .is_some_and(|current| same_binding(current, binding))
        {
            return Err(format!("shortcut_conflict:{}", action.as_str()));
        }
    }
    Ok(())
}

/// Resolves `(quick_translate_enabled, autofill_selected_text)` from stored
/// preferences, migrating legacy `translation_selection_enabled` and
/// `openTranslation` disabled state when the newer keys are absent.
pub fn resolve_quick_translate_state(
    read: &impl Fn(&str) -> Option<String>,
    disabled: &[ShortcutAction],
) -> (bool, bool) {
    let (quick_enabled, mut autofill) = match read("translation_quick_translate_enabled") {
        Some(value) => (value != "false", true),
        None => {
            let legacy_selection =
                read("translation_selection_enabled").as_deref() != Some("false");
            if legacy_selection {
                (true, true)
            } else {
                let legacy_open_disabled = disabled.contains(&ShortcutAction::OpenTranslation)
                    || read("translation_shortcuts")
                        .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok())
                        .is_none_or(|value| value.get("openTranslation").is_none());
                (!legacy_open_disabled, false)
            }
        }
    };
    if let Some(value) = read("translation_autofill_selected_text") {
        autofill = value != "false";
    }
    (quick_enabled, autofill)
}

fn is_native_close_binding(binding: &KeyBinding) -> bool {
    cfg!(target_os = "macos") && binding.code == "KeyW" && binding.modifiers == ["meta"]
}

fn validate_window_reservation(binding: &KeyBinding) -> Result<(), String> {
    if is_native_close_binding(binding) {
        return Err("shortcut_reserved_close_window".into());
    }
    Ok(())
}

pub fn validate_quick_paste_reservation(binding: &KeyBinding) -> Result<(), String> {
    if cfg!(target_os = "macos") && binding.modifiers == ["meta"] {
        if let Some(rest) = binding.code.strip_prefix("Digit") {
            if matches!(rest.as_bytes(), [b'0'..=b'9']) {
                return Err("shortcut_reserved_quick_paste".into());
            }
        }
    }
    Ok(())
}

pub fn validate_fixed_builtin_reservation(
    binding: &KeyBinding,
    global: bool,
) -> Result<(), String> {
    let primary = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "control"
    };
    if binding.code == "KeyC" && binding.modifiers == [primary] {
        return Err("shortcut_reserved_fixed".into());
    }
    if !global
        && ((binding.modifiers.is_empty()
            && matches!(
                binding.code.as_str(),
                "Escape"
                    | "Tab"
                    | "Enter"
                    | "Space"
                    | "ArrowUp"
                    | "ArrowDown"
                    | "ArrowLeft"
                    | "ArrowRight"
                    | "Home"
                    | "End"
            ))
            || (binding.code == "Tab" && binding.modifiers == ["shift"]))
    {
        return Err("shortcut_reserved_fixed".into());
    }
    Ok(())
}

/// Letters a pinned clipboard record may keep for Command-paste.
/// Skips letters already used by Command chords, including text editing.
pub const PIN_PASTE_LETTERS: &str = "BEGHIJLMQRUY";

pub fn pin_paste_letter(binding: &KeyBinding) -> Option<char> {
    let binding = normalize_binding(binding.clone()).ok()?;
    if binding.modifiers != ["meta"] {
        return None;
    }
    let mut chars = binding.code.strip_prefix("Key")?.chars();
    let letter = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    normalize_pin_paste_letter(&letter.to_string())
}

pub fn normalize_pin_paste_letter(value: &str) -> Option<char> {
    let mut chars = value.chars();
    let letter = chars.next()?;
    if chars.next().is_some() || !PIN_PASTE_LETTERS.contains(letter) {
        return None;
    }
    Some(letter)
}

pub fn blocked_pin_paste_letters(
    read: impl Fn(&str) -> Option<String>,
) -> std::collections::HashSet<char> {
    let mut blocked = std::collections::HashSet::new();
    let primary = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "control"
    };
    let records = ClipboardRecordShortcuts::from_store(read("clipboard_record_shortcuts"));
    for (_, slot) in records.entries() {
        if slot.enabled {
            if let Some(letter) = slot.binding.as_ref().and_then(pin_paste_letter) {
                blocked.insert(letter);
            }
        }
    }
    let translation = TranslationShortcuts::from_store(&read, primary);
    let disabled: Vec<ShortcutAction> = read("translation_disabled_shortcuts")
        .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
        .map(|items| {
            items
                .iter()
                .filter_map(|action| ShortcutAction::parse(action).ok())
                .collect()
        })
        .unwrap_or_default();
    let (quick_translate_enabled, _) = resolve_quick_translate_state(&read, &disabled);
    let screenshot_translate_enabled =
        read("translation_screenshot_translate_enabled").as_deref() != Some("false");
    for action in TRANSLATION_ACTIONS {
        let enabled = match action {
            ShortcutAction::OpenTranslation => quick_translate_enabled,
            ShortcutAction::ScreenshotTranslation => screenshot_translate_enabled,
            _ => true,
        };
        if enabled {
            if let Some(letter) = translation.get(action).and_then(pin_paste_letter) {
                blocked.insert(letter);
            }
        }
    }
    if read("clipboard_shortcut_enabled").as_deref() != Some("false") {
        let binding = match read("clipboard_shortcut") {
            Some(value) => serde_json::from_str::<Option<KeyBinding>>(&value).unwrap_or(None),
            None => Some(clipboard_binding()),
        };
        if let Some(letter) = binding.as_ref().and_then(pin_paste_letter) {
            blocked.insert(letter);
        }
    }
    blocked
}

fn is_function_key(code: &str) -> bool {
    code.strip_prefix('F')
        .and_then(|digits| digits.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number))
}

fn validate_global_binding(binding: &KeyBinding) -> Result<(), String> {
    if binding.modifiers.is_empty() && !is_function_key(&binding.code) {
        return Err("shortcut_global_modifier".into());
    }
    Ok(())
}

pub fn validate_clipboard_binding(
    binding: KeyBinding,
    shortcuts: &TranslationShortcuts,
) -> Result<KeyBinding, String> {
    let binding = normalize_binding(binding)?;
    validate_global_binding(&binding)?;
    validate_window_reservation(&binding)?;
    validate_fixed_builtin_reservation(&binding, true)?;
    translation_conflict(shortcuts, None, &binding)?;
    Ok(binding)
}

pub fn assign_shortcut(
    shortcuts: &TranslationShortcuts,
    action: ShortcutAction,
    binding: Option<KeyBinding>,
    clipboard: Option<&KeyBinding>,
) -> Result<TranslationShortcuts, String> {
    if !action.is_customizable() {
        return Err("invalid_argument".into());
    }
    let binding = binding.map(normalize_binding).transpose()?;
    if let Some(binding) = &binding {
        if action.is_global() {
            validate_global_binding(binding)?;
        }
        validate_window_reservation(binding)?;
        if action.is_global() || is_general_window_action(action) {
            validate_quick_paste_reservation(binding)?;
        }
        validate_fixed_builtin_reservation(binding, action.is_global())?;
        if clipboard.is_some_and(|clipboard| same_binding(binding, clipboard)) {
            return Err("shortcut_clipboard".into());
        }
        translation_conflict(shortcuts, Some(action), binding)?;
    }
    let mut next = shortcuts.clone();
    next.set(action, binding);
    Ok(next)
}

pub fn same_binding(left: &KeyBinding, right: &KeyBinding) -> bool {
    let Ok(left) = normalize_binding(left.clone()) else {
        return false;
    };
    let Ok(right) = normalize_binding(right.clone()) else {
        return false;
    };
    left.code == right.code && left.modifiers == right.modifiers
}

fn supported_code(code: &str) -> bool {
    use tauri_plugin_global_shortcut::Code;
    code.parse::<Code>()
        .is_ok_and(|key| key != Code::Unidentified && key.to_string() == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_record_shortcuts_always_load_defaults_and_reject_mutations() {
        use ClipboardRecordAction::*;
        let defaults = ClipboardRecordShortcuts::default();
        let stored = serde_json::json!({
            "saveImage": { "binding": { "code": "KeyS", "modifiers": ["alt"] }, "enabled": true },
            "pastePlain": { "binding": { "code": "KeyJ", "modifiers": ["alt"] }, "enabled": false },
            "translate": { "binding": null, "enabled": false },
            "pin": { "binding": { "code": "KeyG", "modifiers": ["alt"] }, "enabled": false },
            "favorite": { "binding": { "code": "KeyC", "modifiers": ["alt"] }, "enabled": false },
            "delete": { "binding": { "code": "KeyJ", "modifiers": [] }, "enabled": false },
            "preview": { "binding": { "code": "KeyY", "modifiers": ["meta"] }, "enabled": false },
            "note": { "binding": null, "enabled": false },
            "openTarget": { "binding": null, "enabled": false },
            "switchCategory": { "binding": { "code": "Tab", "modifiers": [] }, "enabled": true },
        });
        let loaded = ClipboardRecordShortcuts::from_store(Some(stored.to_string()));
        assert_eq!(
            serde_json::to_value(&loaded).unwrap(),
            serde_json::to_value(&defaults).unwrap()
        );
        let mut mutable = loaded;
        for action in [
            Preview, Note, OpenTarget, Translate, Favorite, Pin, Delete, PastePlain,
        ] {
            assert!(!action.is_customizable());
            assert_eq!(
                mutable.set(action, Some(KeyBinding::new("KeyJ", &["alt"])), None, &[]),
                Err("invalid_argument".into())
            );
            assert_eq!(
                mutable.set(action, None, Some(false), &[]),
                Err("invalid_argument".into())
            );
        }
        for retired in [
            "saveImage",
            "switchCategory",
            "copy",
            "paste",
            "copyRecord",
            "focusRecords",
            "pasteRecord",
        ] {
            assert!(serde_json::from_value::<ClipboardRecordAction>(retired.into()).is_err());
        }
    }

    #[test]
    fn record_conflicts_follow_their_context_in_both_directions() {
        use ClipboardRecordAction::{Delete, PastePlain};
        use ShortcutAction::{FocusSearch, OpenTranslation};
        let mut translation = TranslationShortcuts::defaults("meta");
        let records = ClipboardRecordShortcuts::default();
        let plain_key = records.paste_plain.binding.clone().unwrap();
        let delete_key = records.delete.binding.clone().unwrap();
        for (action, key) in [
            (FocusSearch, &plain_key),
            (OpenTranslation, &plain_key),
            (FocusSearch, &delete_key),
            (OpenTranslation, &delete_key),
        ] {
            translation.set(action, Some(key.clone()));
            assert!(records.conflicts_with_translation(action, key));
            assert!(translation.conflicts_with_records(&records));
            assert!(translation
                .bindings_for_record(PastePlain)
                .any(|used| used == key));
            assert!(translation
                .bindings_for_record(Delete)
                .any(|used| used == key));
            translation = TranslationShortcuts::defaults("meta");
        }
    }

    #[test]
    fn quick_translate_and_clipboard_translate_defaults_are_distinct_and_strictly_exclusive() {
        use ClipboardRecordAction::{Favorite, Translate};
        use ShortcutAction::{FocusSearch, OpenTranslation};
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let quick_key = KeyBinding::new("F1", &[]);
        let record_key = KeyBinding::new("KeyT", &[primary]);
        let launch = TranslationShortcuts::defaults(primary);
        let records = ClipboardRecordShortcuts::default();
        assert_eq!(launch.open_translation.as_ref(), Some(&quick_key));
        assert_eq!(records.translate.binding.as_ref(), Some(&record_key));
        assert!(!launch.conflicts_with_records(&records));
        assert!(records.conflicts_with_translation(OpenTranslation, &record_key));
        assert!(records.conflicts_with_translation(FocusSearch, &record_key));
        assert!(launch
            .bindings_for_record(Favorite)
            .any(|binding| binding == &quick_key));
        assert!(launch
            .bindings_for_record(Translate)
            .any(|binding| binding == &quick_key));
    }

    #[test]
    fn upgrade_legacy_translate_defaults_migrates_legacy_quick_translate_when_target_is_free() {
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let legacy_open = KeyBinding::new("KeyT", &[primary]);
        let next_open = KeyBinding::new("F1", &[]);
        let next_record = KeyBinding::new("KeyT", &[primary]);

        // Legacy Quick Translate default (⌘T on macOS) migrates to F1 while clipboard translate stays ⌘T.
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.open_translation = Some(legacy_open.clone());
        let mut records = ClipboardRecordShortcuts::default();
        upgrade_legacy_translate_defaults(&mut records, &mut translation, None);
        assert_eq!(translation.open_translation.as_ref(), Some(&next_open));
        assert_eq!(records.translate.binding.as_ref(), Some(&next_record));

        // Occupied clipboard global shortcut skips migration safely.
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.open_translation = Some(legacy_open.clone());
        let mut records = ClipboardRecordShortcuts::default();
        upgrade_legacy_translate_defaults(&mut records, &mut translation, Some(&next_open));
        assert_eq!(translation.open_translation.as_ref(), Some(&legacy_open));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fixed_clipboard_digits_reserve_the_panel_across_global_and_window_actions() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        for digit_code in ["Digit1", "Digit4", "Digit5", "Digit9", "Digit0"] {
            let digit = KeyBinding::new(digit_code, &["meta"]);
            assert_eq!(
                assign_shortcut(
                    &shortcuts,
                    ShortcutAction::OpenTranslation,
                    Some(digit.clone()),
                    None
                ),
                Err("shortcut_reserved_quick_paste".into())
            );
            assert_eq!(
                assign_shortcut(&shortcuts, ShortcutAction::Pin, Some(digit), None),
                Err("invalid_argument".into())
            );
        }
        assert!(
            validate_quick_paste_reservation(&KeyBinding::new("Digit5", &["meta", "shift"]))
                .is_ok()
        );
    }

    #[test]
    fn fixed_note_and_open_target_heal_conflicting_custom_keys_and_ignore_legacy_ocr() {
        let defaults = ClipboardRecordShortcuts::default();
        let mut stored = serde_json::to_value(&defaults).unwrap();
        let object = stored.as_object_mut().unwrap();
        let note = object.remove("note").unwrap();
        let translate = object.remove("translate").unwrap();
        object.insert(
            "ocr".into(),
            serde_json::json!({ "binding": { "code": "KeyO", "modifiers": ["shift", "meta"] }, "enabled": true }),
        );
        object.insert("pin".into(), note.clone());
        let restored = serde_json::to_value(ClipboardRecordShortcuts::from_store(Some(
            stored.to_string(),
        )))
        .unwrap();
        assert_eq!(restored["note"], note);
        assert_eq!(
            restored["pin"],
            serde_json::to_value(&defaults.pin).unwrap()
        );
        assert!(restored.get("ocr").is_none());
        assert_eq!(restored["translate"], translate);
    }

    #[test]
    fn fixed_open_target_heals_colliding_custom_favorite_binding() {
        let defaults = ClipboardRecordShortcuts::default();
        let mut stored = serde_json::to_value(&defaults).unwrap();
        let open = stored
            .as_object_mut()
            .unwrap()
            .remove("openTarget")
            .unwrap();
        let restore = |stored: &serde_json::Value| {
            serde_json::to_value(ClipboardRecordShortcuts::from_store(Some(
                stored.to_string(),
            )))
            .unwrap()
        };
        assert_eq!(restore(&stored)["openTarget"], open);
        stored["favorite"] = open.clone();
        let restored = restore(&stored);
        assert_eq!(restored["openTarget"], open);
        assert_eq!(
            restored["favorite"],
            serde_json::to_value(&defaults.favorite).unwrap()
        );
    }

    #[test]
    fn defaults_follow_the_platform_modifier_and_keep_current_bindings() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        assert_eq!(shortcuts.open_translation, Some(KeyBinding::new("F1", &[])));
        assert_eq!(
            TranslationShortcuts::defaults("control").open_translation,
            Some(KeyBinding::new("F1", &[]))
        );
        assert_eq!(
            shortcuts.screenshot_translation,
            Some(KeyBinding::new("F2", &[]))
        );
        assert_eq!(
            TranslationShortcuts::defaults("control").screenshot_translation,
            Some(KeyBinding::new("F2", &[]))
        );
        assert_eq!(
            shortcuts.focus_search,
            Some(KeyBinding::new("KeyF", &["meta"]))
        );
        assert_eq!(shortcuts.pin, Some(KeyBinding::new("KeyP", &["meta"])));
        assert_eq!(
            TranslationShortcuts::defaults("control").show_shortcuts,
            Some(KeyBinding::new("KeyK", &["control"]))
        );
    }

    #[test]
    fn legacy_pin_window_default_moves_to_primary_p() {
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let old_window = KeyBinding::new("KeyP", &[primary, "shift"]);
        let window_pin = TranslationShortcuts::defaults(primary).pin.unwrap();
        let mut records = ClipboardRecordShortcuts::default();
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.pin = Some(old_window);
        upgrade_legacy_pin_defaults(&mut records, &mut translation, None);
        assert_eq!(translation.pin, Some(window_pin));
    }

    #[test]
    fn fixed_window_shortcuts_always_load_defaults_and_reject_mutations() {
        let mut old = serde_json::to_value(TranslationShortcuts::defaults("meta")).unwrap();
        old["focusSearch"] = serde_json::to_value(KeyBinding::new("Comma", &["meta"])).unwrap();
        old["pin"] = serde_json::to_value(KeyBinding::new("KeyJ", &["alt"])).unwrap();
        old.as_object_mut().unwrap().remove("openSettings");
        old.as_object_mut().unwrap().remove("showShortcuts");
        let loaded = TranslationShortcuts::from_store(
            |key| (key == "translation_shortcuts").then(|| old.to_string()),
            "meta",
        );
        assert_eq!(loaded, TranslationShortcuts::defaults("meta"));
        for fixed in [
            ShortcutAction::Pin,
            ShortcutAction::FocusSearch,
            ShortcutAction::ShowShortcuts,
            ShortcutAction::OpenSettings,
        ] {
            assert_eq!(
                assign_shortcut(
                    &loaded,
                    fixed,
                    Some(KeyBinding::new("KeyJ", &["alt"])),
                    None
                ),
                Err("invalid_argument".into())
            );
        }
    }

    #[test]
    fn reconcile_fixed_shortcut_collisions_heals_conflicts_with_fixed_and_builtin_keys() {
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let mut translation = TranslationShortcuts::defaults(primary);
        let mut records = ClipboardRecordShortcuts::default();
        let mut clipboard = Some(KeyBinding::new("KeyF", &[primary]));
        translation.open_translation = Some(KeyBinding::new("KeyC", &[primary]));
        records.translate.binding = Some(KeyBinding::new("KeyO", &[primary]));
        records.delete.binding = Some(KeyBinding::new("Tab", &[]));

        reconcile_fixed_shortcut_collisions(&mut records, &mut translation, &mut clipboard);

        assert_eq!(clipboard, Some(clipboard_binding()));
        assert_eq!(
            translation.open_translation,
            Some(KeyBinding::new("F1", &[]))
        );
        assert_eq!(
            records.translate.binding,
            Some(KeyBinding::new("KeyT", &[primary]))
        );
        assert_eq!(
            records.delete.binding,
            Some(KeyBinding::new("Backspace", &[primary]))
        );
    }

    #[test]
    fn quick_translate_cannot_share_other_actions_and_restores_to_default() {
        use ShortcutAction::OpenTranslation;
        let defaults = TranslationShortcuts::defaults("meta");
        let custom = Some(KeyBinding::new("F7", &[]));
        let next = assign_shortcut(&defaults, OpenTranslation, custom.clone(), None).unwrap();
        assert_eq!(next.get(OpenTranslation), custom.as_ref());
        assert_eq!(
            assign_shortcut(
                &next,
                OpenTranslation,
                Some(KeyBinding::new("KeyF", &["meta"])),
                None
            ),
            Err("shortcut_conflict:focusSearch".into())
        );
        assert_eq!(next.restore_group(false, "meta", None).unwrap(), defaults);
    }

    #[test]
    fn clipboard_and_translation_respect_each_others_current_bindings() {
        let translations = TranslationShortcuts::defaults("meta");
        let new_clipboard = KeyBinding::new("KeyJ", &["control"]);
        assert_eq!(
            validate_clipboard_binding(KeyBinding::new("F1", &[]), &translations),
            Err("shortcut_conflict:openTranslation".into())
        );
        assert_eq!(
            validate_clipboard_binding(new_clipboard.clone(), &translations),
            Ok(new_clipboard.clone())
        );
        assert_eq!(
            assign_shortcut(
                &translations,
                ShortcutAction::OpenTranslation,
                Some(new_clipboard.clone()),
                Some(&new_clipboard)
            ),
            Err("shortcut_clipboard".into())
        );
        assert!(assign_shortcut(
            &translations,
            ShortcutAction::OpenTranslation,
            Some(clipboard_binding()),
            Some(&new_clipboard)
        )
        .is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reserves_command_w_for_native_close_across_shortcut_domains() {
        let translation = TranslationShortcuts::defaults("meta");
        let mut records = ClipboardRecordShortcuts::default();
        let close = KeyBinding::new("KeyW", &["meta"]);
        let before = serde_json::to_value(&records).unwrap();
        assert_eq!(
            assign_shortcut(
                &translation,
                ShortcutAction::OpenTranslation,
                Some(close.clone()),
                None
            ),
            Err("shortcut_reserved_close_window".into())
        );
        assert_eq!(
            validate_clipboard_binding(close.clone(), &translation),
            Err("shortcut_reserved_close_window".into())
        );
        assert_eq!(
            records.set(ClipboardRecordAction::Delete, Some(close), None, &[]),
            Err("invalid_argument".into())
        );
        assert_eq!(serde_json::to_value(records).unwrap(), before);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn clears_only_reserved_bindings_when_loading_existing_shortcuts() {
        let close = KeyBinding::new("KeyW", &["meta"]);
        let mut translation = TranslationShortcuts::defaults("meta");
        translation.open_translation = Some(close.clone());
        let mut stored = serde_json::to_value(&translation).unwrap();
        stored["selection"] = serde_json::to_value(&close).unwrap();
        stored.as_object_mut().unwrap().remove("openTranslation");
        let restored = TranslationShortcuts::from_store(
            |key| (key == "translation_shortcuts").then(|| stored.to_string()),
            "meta",
        );
        translation.open_translation = None;
        assert_eq!(restored, translation);

        let mut records = ClipboardRecordShortcuts::default();
        records.delete.binding = Some(close);
        records.delete.enabled = false;
        records.favorite.binding = Some(KeyBinding::new("KeyJ", &["alt"]));
        let restored =
            ClipboardRecordShortcuts::from_store(Some(serde_json::to_string(&records).unwrap()));
        assert_eq!(
            serde_json::to_value(restored).unwrap(),
            serde_json::to_value(ClipboardRecordShortcuts::default()).unwrap()
        );
    }

    #[test]
    fn rejects_duplicate_shortcuts_and_reserved_builtin_keys() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        for (code, modifiers) in [
            ("KeyW", &["control"][..]),
            ("KeyW", &["meta", "shift"][..]),
            ("KeyZ", &["control", "shift"][..]),
            ("KeyZ", &["meta", "shift"][..]),
        ] {
            let binding = KeyBinding::new(code, modifiers);
            assert!(assign_shortcut(
                &shortcuts,
                ShortcutAction::OpenTranslation,
                Some(binding),
                Some(&clipboard_binding())
            )
            .is_ok());
        }
        assert_eq!(
            assign_shortcut(
                &shortcuts,
                ShortcutAction::OpenTranslation,
                Some(KeyBinding::new("Backquote", &["control"])),
                Some(&clipboard_binding())
            )
            .unwrap_err(),
            "shortcut_clipboard"
        );
        assert_eq!(
            assign_shortcut(
                &shortcuts,
                ShortcutAction::OpenTranslation,
                Some(KeyBinding::new("KeyF", &["meta"])),
                Some(&clipboard_binding())
            )
            .unwrap_err(),
            "shortcut_conflict:focusSearch"
        );
        assert_eq!(
            assign_shortcut(
                &shortcuts,
                ShortcutAction::OpenTranslation,
                Some(KeyBinding::new(
                    "KeyC",
                    &[if cfg!(target_os = "macos") {
                        "meta"
                    } else {
                        "control"
                    }]
                )),
                Some(&clipboard_binding())
            )
            .unwrap_err(),
            "shortcut_reserved_fixed"
        );
        let cleared = assign_shortcut(
            &shortcuts,
            ShortcutAction::OpenTranslation,
            None,
            Some(&clipboard_binding()),
        )
        .unwrap();
        assert_eq!(cleared.open_translation, None);
        let rebound = assign_shortcut(
            &shortcuts,
            ShortcutAction::OpenTranslation,
            Some(KeyBinding::new("KeyJ", &["alt", "meta"])),
            Some(&clipboard_binding()),
        )
        .unwrap();
        assert_eq!(
            rebound.open_translation,
            Some(KeyBinding::new("KeyJ", &["alt", "meta"]))
        );
    }

    #[test]
    fn restore_global_subsets_restores_global_defaults_and_keeps_fixed_window_defaults() {
        use ShortcutAction::OpenTranslation;

        // TranslationShortcuts::restore_actions restores Quick Translate and keeps fixed window defaults.
        let mut translation = TranslationShortcuts::defaults("meta");
        translation.open_translation = Some(KeyBinding::new("F8", &[]));

        let only_global = translation
            .restore_actions(&[OpenTranslation], "meta", None)
            .unwrap();
        assert_eq!(
            only_global.open_translation,
            Some(KeyBinding::new("F1", &[]))
        );
        assert_eq!(
            only_global.focus_search,
            Some(KeyBinding::new("KeyF", &["meta"]))
        );
        assert_eq!(only_global.pin, Some(KeyBinding::new("KeyP", &["meta"])));
    }

    #[test]
    fn global_shortcuts_reject_bare_escape_and_non_function_keys() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        for code in ["Escape", "KeyA", "Space", "Enter", "Backspace"] {
            let bare = KeyBinding::new(code, &[]);
            assert_eq!(
                validate_clipboard_binding(bare.clone(), &shortcuts),
                Err("shortcut_global_modifier".into())
            );
            assert_eq!(
                assign_shortcut(
                    &shortcuts,
                    ShortcutAction::OpenTranslation,
                    Some(bare),
                    None
                ),
                Err("shortcut_global_modifier".into())
            );
        }
        assert!(validate_clipboard_binding(KeyBinding::new("F6", &[]), &shortcuts).is_ok());
        assert!(assign_shortcut(
            &shortcuts,
            ShortcutAction::OpenTranslation,
            Some(KeyBinding::new("F8", &[])),
            None
        )
        .is_ok());
        assert!(validate_clipboard_binding(KeyBinding::new("KeyL", &["alt"]), &shortcuts).is_ok());

        assert_eq!(
            validate_fixed_builtin_reservation(&KeyBinding::new("Tab", &["shift"]), false),
            Err("shortcut_reserved_fixed".into())
        );
        assert!(
            validate_fixed_builtin_reservation(&KeyBinding::new("Tab", &["shift"]), true).is_ok()
        );

        let legacy_json = serde_json::json!({
            "selection": { "code": "Escape", "modifiers": [] },
            "openTranslation": { "code": "KeyA", "modifiers": [] },
            "translate": { "code": "Enter", "modifiers": ["meta"] },
            "copyPrimary": { "code": "Digit1", "modifiers": ["meta"] },
            "copySecondary": { "code": "Digit2", "modifiers": ["meta"] },
            "pin": { "code": "KeyP", "modifiers": ["meta"] }
        })
        .to_string();
        let loaded = TranslationShortcuts::from_store(
            |key| (key == "translation_shortcuts").then(|| legacy_json.clone()),
            "meta",
        );
        assert_eq!(loaded.open_translation, None);
    }

    #[test]
    fn blocked_pin_paste_letters_ignores_retired_disabled_shortcuts() {
        let mut translation = TranslationShortcuts::defaults("meta");
        translation.pin = Some(KeyBinding::new("KeyB", &["meta"]));
        let translation_json = serde_json::to_string(&translation).unwrap();
        let blocked = blocked_pin_paste_letters(|key| match key {
            "translation_shortcuts" => Some(translation_json.clone()),
            "translation_disabled_shortcuts" => Some(r#"["copyPrimary","translate","pin"]"#.into()),
            _ => None,
        });
        assert!(!blocked.contains(&'B'));
    }

    #[test]
    fn screenshot_translation_defaults_rebind_conflict_and_upgrade() {
        let defaults = TranslationShortcuts::defaults("meta");
        assert_eq!(
            defaults.screenshot_translation,
            Some(KeyBinding::new("F2", &[]))
        );
        // Conflicts with Quick Translate default (F1) are rejected.
        assert!(assign_shortcut(
            &defaults,
            ShortcutAction::ScreenshotTranslation,
            defaults.open_translation.clone(),
            None
        )
        .is_err());
        // Customizing and restoring works independently of fixed shortcuts.
        let custom = Some(KeyBinding::new("KeyX", &["alt", "shift"]));
        let rebound = assign_shortcut(
            &defaults,
            ShortcutAction::ScreenshotTranslation,
            custom.clone(),
            None,
        )
        .unwrap();
        assert_eq!(rebound.screenshot_translation, custom);
        let restored = rebound
            .restore_actions(
                &[
                    ShortcutAction::OpenTranslation,
                    ShortcutAction::ScreenshotTranslation,
                ],
                "meta",
                None,
            )
            .unwrap();
        assert_eq!(
            restored.screenshot_translation,
            defaults.screenshot_translation
        );
        // Upgrading stored JSON without screenshotTranslation fills F2 when free,
        // or clears it if openTranslation already occupies F2.
        let legacy_free = serde_json::json!({
            "openTranslation": { "code": "F1", "modifiers": [] },
            "pin": { "code": "KeyP", "modifiers": ["meta"] }
        })
        .to_string();
        let upgraded_free = TranslationShortcuts::from_store(
            |key| (key == "translation_shortcuts").then(|| legacy_free.clone()),
            "meta",
        );
        assert_eq!(
            upgraded_free.screenshot_translation,
            Some(KeyBinding::new("F2", &[]))
        );
        let legacy_taken = serde_json::json!({
            "openTranslation": { "code": "F2", "modifiers": [] },
            "pin": { "code": "KeyP", "modifiers": ["meta"] }
        })
        .to_string();
        let upgraded_taken = TranslationShortcuts::from_store(
            |key| (key == "translation_shortcuts").then(|| legacy_taken.clone()),
            "meta",
        );
        assert_eq!(upgraded_taken.screenshot_translation, None);
    }
}
