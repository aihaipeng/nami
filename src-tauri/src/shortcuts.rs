use serde::{Deserialize, Serialize};

pub const CLIPBOARD_SHORTCUT_CODE: &str = "Backquote";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutAction {
    Selection,
    OpenTranslation,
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
            "selection" => Self::Selection,
            "openTranslation" => Self::OpenTranslation,
            "pin" => Self::Pin,
            "showShortcuts" => Self::ShowShortcuts,
            "focusSearch" => Self::FocusSearch,
            "openSettings" => Self::OpenSettings,
            _ => return Err("invalid_argument".into()),
        })
    }

    pub fn is_global_translation(self) -> bool {
        matches!(self, Self::Selection | Self::OpenTranslation)
    }

    pub fn is_global(self) -> bool {
        self.is_global_translation()
    }

    fn shared_with_clipboard(self) -> bool {
        self.is_global() || is_general_window_action(self)
    }

    fn overlaps_record_action(self, record: ClipboardRecordAction, binding: &KeyBinding) -> bool {
        if self.is_global_translation()
            && record == ClipboardRecordAction::Translate
            && is_clipboard_translate_launch_key(binding)
        {
            return false;
        }
        self.shared_with_clipboard() || record.shared_with_translation()
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::OpenTranslation => "openTranslation",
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
    pub selection: Option<KeyBinding>,
    #[serde(default)]
    pub open_translation: Option<KeyBinding>,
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
            selection: Some(KeyBinding::new("KeyT", &[primary])),
            open_translation: Some(KeyBinding::new("KeyT", &[primary])),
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
        let (keys, mut shortcuts) =
            stored.unwrap_or_else(|| (serde_json::Value::Null, defaults.clone()));
        if keys.get("openTranslation").is_none() {
            shortcuts.open_translation = shortcuts.selection.clone();
        }
        for action in TRANSLATION_ACTIONS {
            if shortcuts.get(action).is_some_and(|binding| {
                is_native_close_binding(binding)
                    || (action.is_global() && validate_global_binding(binding).is_err())
            }) {
                shortcuts.set(action, None);
            }
        }
        let clipboard = read("clipboard_shortcut")
            .and_then(|value| serde_json::from_str::<Option<KeyBinding>>(&value).ok())
            .unwrap_or_else(|| Some(clipboard_binding()));
        let records = ClipboardRecordShortcuts::from_store(read("clipboard_record_shortcuts"));
        for action in [
            ShortcutAction::ShowShortcuts,
            ShortcutAction::FocusSearch,
            ShortcutAction::OpenSettings,
        ] {
            if keys.get(action.as_str()).is_none() {
                let binding = defaults.get(action).cloned().filter(|binding| {
                    !records.conflicts(binding, None)
                        && !clipboard
                            .as_ref()
                            .is_some_and(|current| same_binding(current, binding))
                        && translation_conflict(&shortcuts, Some(action), binding).is_ok()
                });
                shortcuts.set(action, binding);
            }
        }
        shortcuts
    }

    pub fn bindings_for_record(
        &self,
        record: ClipboardRecordAction,
    ) -> impl Iterator<Item = &KeyBinding> {
        TRANSLATION_ACTIONS.into_iter().filter_map(move |action| {
            self.get(action)
                .filter(|binding| action.overlaps_record_action(record, binding))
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
            next.set(*action, None);
        }
        for action in actions {
            next = assign_shortcut(&next, *action, defaults.get(*action).cloned(), clipboard)?;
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
            ShortcutAction::Selection => self.selection.as_ref(),
            ShortcutAction::OpenTranslation => self.open_translation.as_ref(),
            ShortcutAction::Pin => self.pin.as_ref(),
            ShortcutAction::ShowShortcuts => self.show_shortcuts.as_ref(),
            ShortcutAction::FocusSearch => self.focus_search.as_ref(),
            ShortcutAction::OpenSettings => self.open_settings.as_ref(),
        }
    }

    pub fn set(&mut self, action: ShortcutAction, binding: Option<KeyBinding>) {
        let slot = match action {
            ShortcutAction::Selection => &mut self.selection,
            ShortcutAction::OpenTranslation => &mut self.open_translation,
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
        let shifted = if primary == "meta" {
            ["shift", "meta"]
        } else {
            ["control", "shift"]
        };
        Self {
            preview: enabled("Space", &[]),
            note: enabled("KeyN", &[primary]),
            open_target: enabled("KeyO", &[primary]),
            translate: enabled(
                "KeyT",
                if primary == "meta" {
                    &["meta"]
                } else {
                    &shifted
                },
            ),
            favorite: enabled("KeyD", &[primary]),
            pin: enabled(
                "KeyP",
                if primary == "meta" {
                    &["alt", "meta"]
                } else {
                    &["control", "alt"]
                },
            ),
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

    pub fn uses_translate_launch_key(&self) -> bool {
        self.translate.enabled
            && self
                .translate
                .binding
                .as_ref()
                .is_some_and(is_clipboard_translate_launch_key)
    }

    pub fn upgrade_translate_binding(
        &mut self,
        translation: &TranslationShortcuts,
        clipboard: Option<&KeyBinding>,
    ) {
        if cfg!(target_os = "macos")
            && self
                .translate
                .binding
                .as_ref()
                .is_some_and(|key| same_binding(key, &KeyBinding::new("KeyT", &["shift", "meta"])))
        {
            let reserved = std::iter::once(clipboard)
                .chain(
                    translation
                        .bindings_for_record(ClipboardRecordAction::Translate)
                        .map(Some),
                )
                .collect::<Vec<_>>();
            let _ = self.set(
                ClipboardRecordAction::Translate,
                Some(KeyBinding::new("KeyT", &["meta"])),
                None,
                &reserved,
            );
        }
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

    pub fn restore_general(&self) -> Result<Self, String> {
        let restored = Self {
            open_target: self.open_target.clone(),
            translate: self.translate.clone(),
            paste_plain: self.paste_plain.clone(),
            ..Self::default()
        };
        restored.validate_unique()?;
        Ok(restored)
    }

    pub fn restore_records(&self) -> Result<Self, String> {
        let restored = Self::default();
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
            translation.overlaps_record_action(action, binding)
                && shortcut
                    .binding
                    .as_ref()
                    .is_some_and(|key| same_binding(key, binding))
        })
    }

    pub fn set(
        &mut self,
        action: ClipboardRecordAction,
        binding: Option<KeyBinding>,
        enabled: Option<bool>,
        globals: &[Option<&KeyBinding>],
    ) -> Result<(), String> {
        self.set_for_slots(action, binding, enabled, globals, 9)
    }

    pub fn set_for_slots(
        &mut self,
        action: ClipboardRecordAction,
        binding: Option<KeyBinding>,
        enabled: Option<bool>,
        globals: &[Option<&KeyBinding>],
        quick_paste_slot_count: u8,
    ) -> Result<(), String> {
        if binding.is_some() && enabled.is_some() {
            return Err("invalid_argument".into());
        }
        let next = binding.map(normalize_binding).transpose()?;
        let current = || {
            self.entries().into_iter().find_map(|(entry, value)| {
                (entry == action)
                    .then_some(value.binding.as_ref())
                    .flatten()
            })
        };
        if let Some(value) = next
            .as_ref()
            .or_else(|| enabled.filter(|value| *value).and_then(|_| current()))
        {
            validate_window_reservation(value)?;
            validate_quick_paste_reservation_for_slots(value, quick_paste_slot_count)?;
            if action == ClipboardRecordAction::PastePlain
                && (matches!(value.code.as_str(), "Escape" | "Tab")
                    || value.modifiers.is_empty()
                        && matches!(
                            value.code.as_str(),
                            "Space" | "ArrowUp" | "ArrowDown" | "Home" | "End" | "Enter"
                        )
                    || cfg!(target_os = "macos")
                        && value.code == "KeyV"
                        && (value.modifiers == ["meta"] || value.modifiers == ["shift", "meta"]))
            {
                return Err("shortcut_reserved_record_menu".into());
            }
            if self.conflicts(value, Some(action))
                || globals
                    .iter()
                    .flatten()
                    .any(|global| same_binding(value, global))
            {
                return Err("shortcut_clipboard_panel".into());
            }
        }
        let current = match action {
            ClipboardRecordAction::Preview => &mut self.preview,
            ClipboardRecordAction::Note => &mut self.note,
            ClipboardRecordAction::OpenTarget => &mut self.open_target,
            ClipboardRecordAction::Translate => &mut self.translate,
            ClipboardRecordAction::Favorite => &mut self.favorite,
            ClipboardRecordAction::Pin => &mut self.pin,
            ClipboardRecordAction::Delete => &mut self.delete,
            ClipboardRecordAction::PastePlain => &mut self.paste_plain,
        };
        if let Some(enabled) = enabled {
            current.enabled = enabled;
        } else {
            current.binding = next;
        }
        Ok(())
    }

    pub fn from_store(value: Option<String>) -> Self {
        value
            .and_then(|value| {
                let value: serde_json::Value = serde_json::from_str(&value).ok()?;
                let mut shortcuts = serde_json::from_value::<Self>(value.clone()).ok()?;
                let reserved = shortcuts.entries().map(|(action, slot)| {
                    slot.binding
                        .as_ref()
                        .filter(|binding| is_native_close_binding(binding))
                        .map(|_| action)
                });
                for action in reserved.into_iter().flatten() {
                    let _ = shortcuts.set(action, None, None, &[]);
                }
                // Missing defaults must not displace any saved binding.
                for (key, action) in [
                    ("preview", ClipboardRecordAction::Preview),
                    ("note", ClipboardRecordAction::Note),
                    ("favorite", ClipboardRecordAction::Favorite),
                    ("pin", ClipboardRecordAction::Pin),
                    ("delete", ClipboardRecordAction::Delete),
                    ("openTarget", ClipboardRecordAction::OpenTarget),
                    ("translate", ClipboardRecordAction::Translate),
                    ("pastePlain", ClipboardRecordAction::PastePlain),
                ] {
                    if value.get(key).is_none() {
                        let binding =
                            shortcuts
                                .entries()
                                .into_iter()
                                .find_map(|(candidate, slot)| {
                                    (candidate == action)
                                        .then_some(slot.binding.as_ref())
                                        .flatten()
                                });
                        if binding.is_some_and(|binding| shortcuts.conflicts(binding, Some(action)))
                        {
                            let _ = shortcuts.set(action, None, None, &[]);
                        }
                    }
                }
                Some(shortcuts)
            })
            .filter(|shortcuts| {
                shortcuts.entries().into_iter().all(|(action, current)| {
                    current.binding.as_ref().is_none_or(|binding| {
                        normalize_binding(binding.clone()).is_ok()
                            && !shortcuts.conflicts(binding, Some(action))
                    })
                })
            })
            .unwrap_or_default()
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
    let old_record = KeyBinding::new("KeyP", &[primary]);
    if records
        .pin
        .binding
        .as_ref()
        .is_some_and(|key| same_binding(key, &old_record))
    {
        let next = KeyBinding::new(
            "KeyP",
            if primary == "meta" {
                &["alt", "meta"]
            } else {
                &["control", "alt"]
            },
        );
        let reserved = std::iter::once(clipboard)
            .chain(
                translation
                    .bindings_for_record(ClipboardRecordAction::Pin)
                    .map(Some),
            )
            .collect::<Vec<_>>();
        let _ = records.set(ClipboardRecordAction::Pin, Some(next), None, &reserved);
    }
    let old_window = KeyBinding::new("KeyP", &[primary, "shift"]);
    let next_window = KeyBinding::new("KeyP", &[primary]);
    if translation
        .pin
        .as_ref()
        .is_some_and(|key| same_binding(key, &old_window))
        && !records.conflicts_with_translation(ShortcutAction::Pin, &next_window)
    {
        if let Ok(next) = assign_shortcut(
            translation,
            ShortcutAction::Pin,
            Some(next_window),
            clipboard,
        ) {
            *translation = next;
        }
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
    ShortcutAction::Selection,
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
            && !(action.is_global_translation()
                && except.is_some_and(ShortcutAction::is_global_translation))
            && shortcuts
                .get(action)
                .is_some_and(|current| same_binding(current, binding))
        {
            return Err(format!("shortcut_conflict:{}", action.as_str()));
        }
    }
    Ok(())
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

pub fn validate_quick_paste_reservation_for_slots(
    binding: &KeyBinding,
    slot_count: u8,
) -> Result<(), String> {
    let slot_count = slot_count.min(9);
    if cfg!(target_os = "macos") && slot_count > 0 && binding.modifiers == ["meta"] {
        if let Some(digit) =
            binding
                .code
                .strip_prefix("Digit")
                .and_then(|rest| match rest.as_bytes() {
                    [b @ b'1'..=b'9'] => Some(b - b'0'),
                    _ => None,
                })
        {
            if digit <= slot_count {
                return Err("shortcut_reserved_quick_paste".into());
            }
        }
    }
    Ok(())
}

pub fn validate_quick_paste_reservation(binding: &KeyBinding) -> Result<(), String> {
    validate_quick_paste_reservation_for_slots(binding, 9)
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
    let selection_enabled = read("translation_selection_enabled").as_deref() != Some("false");
    for action in TRANSLATION_ACTIONS {
        let enabled = if action == ShortcutAction::Selection {
            selection_enabled
        } else {
            !disabled.contains(&action)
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
    translation_conflict(shortcuts, None, &binding)?;
    Ok(binding)
}

pub fn assign_shortcut(
    shortcuts: &TranslationShortcuts,
    action: ShortcutAction,
    binding: Option<KeyBinding>,
    clipboard: Option<&KeyBinding>,
) -> Result<TranslationShortcuts, String> {
    assign_shortcut_for_slots(shortcuts, action, binding, clipboard, 9)
}

pub fn assign_shortcut_for_slots(
    shortcuts: &TranslationShortcuts,
    action: ShortcutAction,
    binding: Option<KeyBinding>,
    clipboard: Option<&KeyBinding>,
    quick_paste_slot_count: u8,
) -> Result<TranslationShortcuts, String> {
    let binding = binding.map(normalize_binding).transpose()?;
    if let Some(binding) = &binding {
        if action.is_global() {
            validate_global_binding(binding)?;
        }
        validate_window_reservation(binding)?;
        if action.is_global() || is_general_window_action(action) {
            validate_quick_paste_reservation_for_slots(binding, quick_paste_slot_count)?;
        }
        if clipboard.is_some_and(|clipboard| same_binding(binding, clipboard)) {
            return Err("shortcut_clipboard".into());
        }
        translation_conflict(shortcuts, Some(action), binding)?;
    }
    let mut next = shortcuts.clone();
    next.set(action, binding);
    Ok(next)
}

fn is_clipboard_translate_launch_key(binding: &KeyBinding) -> bool {
    cfg!(target_os = "macos") && binding.code == "KeyT" && binding.modifiers == ["meta"]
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
    fn legacy_save_image_binding_does_not_reserve_a_key() {
        let key = KeyBinding::new("KeyS", &["alt"]);
        let stored = serde_json::json!({
            "saveImage": { "binding": key, "enabled": true },
            "pin": { "binding": key, "enabled": true }
        });
        let loaded = ClipboardRecordShortcuts::from_store(Some(stored.to_string()));
        assert_eq!(loaded.pin.binding, Some(key.clone()));
        assert!(loaded.pin.enabled);
        assert!(!loaded.conflicts(&key, Some(ClipboardRecordAction::Pin)));
        assert!(serde_json::to_value(&loaded)
            .unwrap()
            .get("saveImage")
            .is_none());
    }

    #[test]
    fn plain_paste_shortcut_persists_and_reserves_its_binding() {
        use ClipboardRecordAction::{OpenTarget, PastePlain};
        let defaults = ClipboardRecordShortcuts::default();
        let mut custom = ClipboardRecordShortcuts::default();
        let key = KeyBinding::new("KeyJ", &["alt"]);
        custom
            .set(PastePlain, Some(key.clone()), None, &[])
            .unwrap();
        custom.set(PastePlain, None, Some(false), &[]).unwrap();
        assert!(custom
            .set(OpenTarget, Some(key.clone()), None, &[])
            .is_err());
        for code in ["Escape", "Enter"] {
            assert!(custom
                .set(PastePlain, Some(KeyBinding::new(code, &[])), None, &[])
                .is_err());
        }
        let reopened =
            ClipboardRecordShortcuts::from_store(Some(serde_json::to_string(&custom).unwrap()));
        assert_eq!(reopened.paste_plain.binding, Some(key));
        assert!(!reopened.paste_plain.enabled);
        assert_eq!(
            reopened.restore_general().unwrap().paste_plain.binding,
            reopened.paste_plain.binding
        );
        assert_eq!(
            reopened.restore_clipboard().unwrap().paste_plain.binding,
            defaults.paste_plain.binding
        );
    }

    #[test]
    fn record_conflicts_follow_their_context_in_both_directions() {
        use ClipboardRecordAction::{PastePlain, Preview};
        use ShortcutAction::{FocusSearch, OpenTranslation};
        let mut translation = TranslationShortcuts::defaults("meta");
        let mut records = ClipboardRecordShortcuts::default();
        let key = KeyBinding::new("KeyJ", &["alt"]);
        records
            .set(PastePlain, Some(key.clone()), None, &[])
            .unwrap();
        for action in [FocusSearch, OpenTranslation] {
            translation.set(action, Some(key.clone()));
            assert!(translation
                .bindings_for_record(PastePlain)
                .any(|used| used == &key));
            assert!(records.conflicts_with_translation(action, &key));
            assert!(translation.conflicts_with_records(&records));
            assert!(translation
                .bindings_for_record(Preview)
                .any(|used| used == &key));
            translation = TranslationShortcuts::defaults("meta");
        }
        records.set(PastePlain, None, None, &[]).unwrap();
        records.set(Preview, Some(key.clone()), None, &[]).unwrap();
        for action in [FocusSearch, OpenTranslation] {
            translation.set(action, Some(key.clone()));
            assert!(records.conflicts_with_translation(action, &key));
            assert!(translation.conflicts_with_records(&records));
            translation = TranslationShortcuts::defaults("meta");
        }
    }

    #[test]
    fn ignores_retired_switch_category_without_displacing_other_bindings() {
        let mut stored = serde_json::to_value(ClipboardRecordShortcuts::default()).unwrap();
        stored["switchCategory"] = serde_json::json!({
            "binding": {"code": "Tab", "modifiers": []},
            "enabled": true
        });
        stored["preview"] = serde_json::json!({
            "binding": {"code": "KeyJ", "modifiers": []},
            "enabled": false
        });
        assert!(serde_json::from_value::<ClipboardRecordAction>("switchCategory".into()).is_err());
        let loaded = ClipboardRecordShortcuts::from_store(Some(stored.to_string()));
        assert_eq!(loaded.preview.binding, Some(KeyBinding::new("KeyJ", &[])));
        assert!(!loaded.preview.enabled);
        let saved = serde_json::to_value(&loaded).unwrap();
        assert!(saved.get("switchCategory").is_none());
    }

    #[test]
    fn paste_plain_defaults_upgrade_without_overwriting_existing_assignments() {
        use ClipboardRecordAction::*;
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let plain = KeyBinding::new("Enter", &[primary]);
        let defaults = ClipboardRecordShortcuts::default();
        assert_eq!(defaults.paste_plain.binding.as_ref(), Some(&plain));
        assert!(defaults.conflicts_with_translation(ShortcutAction::Pin, &plain));

        let mut legacy = serde_json::to_value(&defaults).unwrap();
        legacy.as_object_mut().unwrap().remove("pastePlain");
        legacy["pasteRecord"] =
            serde_json::json!({"binding":{"code":"Enter","modifiers":[]},"enabled":false});
        let load = |value: &serde_json::Value| {
            ClipboardRecordShortcuts::from_store(Some(value.to_string()))
        };
        let migrated = load(&legacy);
        assert_eq!(migrated.paste_plain.binding.as_ref(), Some(&plain));
        assert!(serde_json::to_value(&migrated)
            .unwrap()
            .get("pasteRecord")
            .is_none());

        legacy["pin"]["binding"] = serde_json::to_value(&plain).unwrap();
        let migrated = load(&legacy);
        assert_eq!(migrated.pin.binding, Some(plain.clone()));
        assert!(migrated.paste_plain.binding.is_none());

        let mut custom = defaults;
        let key = KeyBinding::new("KeyJ", &["alt"]);
        custom
            .set(PastePlain, Some(key.clone()), None, &[])
            .unwrap();
        let reopened = load(&serde_json::to_value(custom).unwrap());
        assert_eq!(
            reopened.restore_general().unwrap().paste_plain.binding,
            Some(key)
        );
        assert_eq!(
            reopened.restore_clipboard().unwrap().paste_plain.binding,
            Some(plain)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn command_t_only_shares_clipboard_translate_with_translation_launch() {
        use ClipboardRecordAction::{Favorite, Translate};
        use ShortcutAction::{FocusSearch, OpenTranslation, Selection};
        let key = KeyBinding::new("KeyT", &["meta"]);
        let launch = TranslationShortcuts::defaults("meta");
        let mut records = ClipboardRecordShortcuts::default();
        assert!(records.uses_translate_launch_key());
        assert!(!launch.conflicts_with_records(&records));
        for action in [Selection, OpenTranslation] {
            assert!(!records.conflicts_with_translation(action, &key));
        }
        assert!(records.conflicts_with_translation(FocusSearch, &key));
        assert!(launch
            .bindings_for_record(Favorite)
            .any(|binding| binding == &key));
        assert!(!launch
            .bindings_for_record(Translate)
            .any(|binding| binding == &key));
        let custom = KeyBinding::new("KeyJ", &["meta"]);
        records
            .set(Translate, Some(custom.clone()), None, &[])
            .unwrap();
        records.upgrade_translate_binding(&launch, None);
        assert_eq!(records.translate.binding, Some(custom.clone()));
        assert!(records.conflicts_with_translation(Selection, &custom));
        let old = KeyBinding::new("KeyT", &["shift", "meta"]);
        records
            .set(Translate, Some(old.clone()), None, &[])
            .unwrap();
        records.set(Translate, None, Some(false), &[]).unwrap();
        records.upgrade_translate_binding(&launch, Some(&key));
        assert_eq!(records.translate.binding, Some(old));
        records.upgrade_translate_binding(&launch, None);
        assert_eq!(records.translate.binding, Some(key));
        assert!(!records.uses_translate_launch_key());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fixed_clipboard_digits_reserve_the_panel_across_global_and_window_actions() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        for digit_code in ["Digit1", "Digit4", "Digit5", "Digit9"] {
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
                Err("shortcut_reserved_quick_paste".into())
            );
        }
        assert!(
            validate_quick_paste_reservation(&KeyBinding::new("Digit5", &["meta", "shift"]))
                .is_ok()
        );
        assert!(validate_quick_paste_reservation(&KeyBinding::new("Digit0", &["meta"])).is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quick_paste_reservation_respects_slot_count() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        let mut records = ClipboardRecordShortcuts::default();

        // 0 disables numeric quick-paste reservation entirely.
        for digit in 1..=9 {
            let binding = KeyBinding::new(&format!("Digit{digit}"), &["meta"]);
            assert!(validate_quick_paste_reservation_for_slots(&binding, 0).is_ok());
            assert!(assign_shortcut_for_slots(
                &shortcuts,
                ShortcutAction::Pin,
                Some(binding.clone()),
                None,
                0
            )
            .is_ok());
            assert!(records
                .set_for_slots(ClipboardRecordAction::Preview, Some(binding), None, &[], 0)
                .is_ok());
        }

        // 3 reserves Digit1..=Digit3 and frees Digit4..=Digit9.
        for digit in 1..=3 {
            let binding = KeyBinding::new(&format!("Digit{digit}"), &["meta"]);
            assert_eq!(
                validate_quick_paste_reservation_for_slots(&binding, 3),
                Err("shortcut_reserved_quick_paste".into())
            );
            assert_eq!(
                assign_shortcut_for_slots(
                    &shortcuts,
                    ShortcutAction::OpenTranslation,
                    Some(binding.clone()),
                    None,
                    3
                ),
                Err("shortcut_reserved_quick_paste".into())
            );
            assert_eq!(
                records.set_for_slots(ClipboardRecordAction::Preview, Some(binding), None, &[], 3),
                Err("shortcut_reserved_quick_paste".into())
            );
        }
        for digit in 4..=9 {
            let binding = KeyBinding::new(&format!("Digit{digit}"), &["meta"]);
            assert!(validate_quick_paste_reservation_for_slots(&binding, 3).is_ok());
            assert!(assign_shortcut_for_slots(
                &shortcuts,
                ShortcutAction::Pin,
                Some(binding.clone()),
                None,
                3
            )
            .is_ok());
            assert!(records
                .set_for_slots(ClipboardRecordAction::Preview, Some(binding), None, &[], 3)
                .is_ok());
        }

        // 9 reserves Digit1..=Digit9.
        for digit in 1..=9 {
            let binding = KeyBinding::new(&format!("Digit{digit}"), &["meta"]);
            assert_eq!(
                validate_quick_paste_reservation_for_slots(&binding, 9),
                Err("shortcut_reserved_quick_paste".into())
            );
        }
    }

    #[test]
    fn panel_shortcuts_preserve_disabled_bindings_and_reject_conflicts() {
        let mut shortcuts = ClipboardRecordShortcuts::default();
        let action = ClipboardRecordAction::Pin;
        let global = KeyBinding::new("KeyJ", &["meta"]);
        for conflict in [shortcuts.favorite.binding.clone().unwrap(), global.clone()] {
            assert_eq!(
                shortcuts.set(action, Some(conflict), None, &[Some(&global)]),
                Err("shortcut_clipboard_panel".into())
            );
        }
        shortcuts.set(action, None, Some(false), &[]).unwrap();
        let new = KeyBinding::new("KeyG", &["alt"]);
        shortcuts.set(action, Some(new.clone()), None, &[]).unwrap();
        let stored = serde_json::to_string(&shortcuts).unwrap();
        let restored = ClipboardRecordShortcuts::from_store(Some(stored));
        assert_eq!(restored.pin.binding, Some(new));
        assert!(!restored.pin.enabled);
    }

    #[test]
    fn older_clipboard_preferences_keep_custom_bindings_and_gain_new_defaults() {
        let restored = ClipboardRecordShortcuts::from_store(Some(
            r#"{
            "favorite":{"binding":{"code":"KeyG","modifiers":["alt"]},"enabled":false},
            "pin":{"binding":null,"enabled":true}
        }"#
            .into(),
        ));
        assert_eq!(
            restored.favorite.binding,
            Some(KeyBinding::new("KeyG", &["alt"]))
        );
        assert!(!restored.favorite.enabled);
        assert!(restored.pin.binding.is_none());
        for (_, shortcut) in restored.entries().into_iter().filter(|(action, _)| {
            !matches!(
                action,
                ClipboardRecordAction::Favorite | ClipboardRecordAction::Pin
            )
        }) {
            let binding = shortcut.binding.clone().unwrap();
            assert_eq!(normalize_binding(binding.clone()), Ok(binding));
            assert!(shortcut.enabled);
        }
    }

    #[test]
    fn shared_record_defaults_match_general_and_do_not_replace_saved_bindings() {
        let defaults = ClipboardRecordShortcuts::default();
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        assert_eq!(
            defaults.preview.binding,
            Some(KeyBinding::new("Space", &[]))
        );
        for (slot, code) in [(&defaults.note, "KeyN"), (&defaults.favorite, "KeyD")] {
            assert_eq!(slot.binding, Some(KeyBinding::new(code, &[primary])));
            assert!(slot.enabled);
        }
        assert!(defaults.entries().into_iter().all(|(_, slot)| slot
            .binding
            .as_ref()
            .is_none_or(|binding| binding.code != "KeyC")));
        assert_eq!(
            defaults.pin.binding,
            Some(KeyBinding::new(
                "KeyP",
                if primary == "meta" {
                    &["alt", "meta"]
                } else {
                    &["control", "alt"]
                },
            ))
        );
        assert!(defaults.pin.enabled);
        let old = serde_json::json!({
            "preview": {"binding": {"code": "KeyY", "modifiers": [primary]}, "enabled": false},
            "pin": {"binding": {"code": "KeyD", "modifiers": [primary]}, "enabled": true},
            "note": {"binding": null, "enabled": true},
        });
        let restored = ClipboardRecordShortcuts::from_store(Some(old.to_string()));
        let saved = serde_json::to_value(restored).unwrap();
        for key in ["preview", "pin", "note"] {
            assert_eq!(saved[key], old[key]);
        }
        assert!(saved["favorite"]["binding"].is_null());
    }

    #[test]
    fn ignores_retired_copy_and_paste_preferences_without_resetting_other_keys() {
        let restored = ClipboardRecordShortcuts::from_store(Some(
            r#"{
            "copy":{"binding":{"code":"KeyY","modifiers":["meta"]},"enabled":true},
            "paste":{"binding":{"code":"KeyJ","modifiers":["alt"]},"enabled":true},
            "pin":{"binding":{"code":"KeyJ","modifiers":["alt"]},"enabled":false}
        }"#
            .into(),
        ));
        assert_eq!(
            restored.pin.binding,
            Some(KeyBinding::new("KeyJ", &["alt"]))
        );
        assert!(!restored.pin.enabled);
        let saved = serde_json::to_value(restored).unwrap();
        assert!(saved.get("copy").is_none() && saved.get("paste").is_none());
        for action in ["copy", "paste"] {
            assert!(serde_json::from_value::<ClipboardRecordAction>(action.into()).is_err());
        }
    }

    #[test]
    fn ignores_retired_navigation_and_paste_record_without_resetting_other_keys() {
        let mut old = serde_json::to_value(ClipboardRecordShortcuts::default()).unwrap();
        for retired in [
            "focusRecords",
            "pasteRecord",
            "navigateUp",
            "navigateDown",
            "previousCategory",
            "nextCategory",
            "switchCategory",
        ] {
            old[retired] = serde_json::json!({
                "binding":{"code":"F8","modifiers":[]},"enabled":true
            });
            assert!(serde_json::from_value::<ClipboardRecordAction>(retired.into()).is_err());
        }
        old["preview"] =
            serde_json::json!({"binding":{"code":"KeyJ","modifiers":[]},"enabled":false});
        let restored = ClipboardRecordShortcuts::from_store(Some(old.to_string()));
        assert_eq!(restored.preview.binding, Some(KeyBinding::new("KeyJ", &[])));
        assert!(!restored.preview.enabled);
        let saved = serde_json::to_value(&restored).unwrap();
        for retired in [
            "focusRecords",
            "pasteRecord",
            "navigateUp",
            "navigateDown",
            "previousCategory",
            "nextCategory",
            "switchCategory",
        ] {
            assert!(saved.get(retired).is_none());
        }
    }

    #[test]
    fn shared_shortcuts_preserve_custom_bindings_and_ignore_retired_copy_record_and_switch_view() {
        let mut old = serde_json::to_value(ClipboardRecordShortcuts::default()).unwrap();
        old["switchView"] =
            serde_json::json!({"binding":{"code":"Tab","modifiers":[]},"enabled":true});
        old["note"] = serde_json::json!({
            "binding":{"code":"KeyC","modifiers":["alt"]},"enabled":false
        });
        old["copyRecord"] = old["note"].clone();
        old["copyRecord"]["enabled"] = true.into();
        assert!(serde_json::from_value::<ClipboardRecordAction>("copyRecord".into()).is_err());
        let restored = ClipboardRecordShortcuts::from_store(Some(old.to_string()));
        assert_eq!(serde_json::to_value(&restored.note).unwrap(), old["note"]);
        assert!(serde_json::to_value(&restored)
            .unwrap()
            .get("copyRecord")
            .is_none());
        let reset = restored.restore_clipboard().unwrap();
        let saved = serde_json::to_value(&reset).unwrap();
        assert!(saved.get("switchView").is_none());
        assert!(saved.get("copyRecord").is_none());
        assert_eq!(saved["note"], old["note"]);
    }

    #[test]
    fn adds_note_and_translate_without_overwriting_a_custom_key_and_ignores_legacy_ocr() {
        let mut stored = serde_json::to_value(ClipboardRecordShortcuts::default()).unwrap();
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
        assert_eq!(restored["pin"], note);
        assert!(restored["note"]["binding"].is_null());
        assert!(restored.get("ocr").is_none());
        assert_eq!(restored["translate"], translate);
    }

    #[test]
    fn open_target_default_yields_to_a_preexisting_binding() {
        let mut stored = serde_json::to_value(ClipboardRecordShortcuts::default()).unwrap();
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
        assert_eq!(restored["favorite"], open);
        assert!(restored["openTarget"]["binding"].is_null());
    }

    #[test]
    fn plain_and_shift_only_shortcuts_survive_reload_and_navigation_reset_is_scoped() {
        use ClipboardRecordAction::*;
        let mut shortcuts = ClipboardRecordShortcuts::default();
        for (action, code, modifiers) in [
            (Preview, "Enter", &[][..]),
            (Delete, "Backspace", &["alt"][..]),
            (PastePlain, "KeyK", &["alt"][..]),
        ] {
            shortcuts
                .set(action, Some(KeyBinding::new(code, modifiers)), None, &[])
                .unwrap();
        }
        shortcuts.set(Preview, None, Some(false), &[]).unwrap();
        let saved = serde_json::to_value(&shortcuts).unwrap();
        let restored = ClipboardRecordShortcuts::from_store(Some(saved.to_string()));
        assert_eq!(serde_json::to_value(&restored).unwrap(), saved);
        let reset = restored.restore_general().unwrap();
        assert_eq!(
            reset.preview.binding,
            ClipboardRecordShortcuts::default().preview.binding
        );
        assert!(reset.preview.enabled);
        assert_eq!(
            reset.paste_plain.binding,
            Some(KeyBinding::new("KeyK", &["alt"]))
        );
        let mut restored = restored;
        let preview = KeyBinding::new("KeyJ", &[]);
        restored
            .set(Preview, Some(preview.clone()), None, &[])
            .unwrap();
        assert_eq!(
            restored.restore_clipboard().unwrap().preview.binding,
            Some(preview)
        );
    }

    #[test]
    fn defaults_follow_the_platform_modifier_and_keep_current_bindings() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        assert_eq!(
            shortcuts.selection,
            Some(KeyBinding::new("KeyT", &["meta"]))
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
    fn legacy_pin_defaults_move_without_replacing_custom_bindings() {
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let old_record = KeyBinding::new("KeyP", &[primary]);
        let old_window = KeyBinding::new("KeyP", &[primary, "shift"]);
        let record_pin = ClipboardRecordShortcuts::default().pin.binding.unwrap();
        let window_pin = TranslationShortcuts::defaults(primary).pin.unwrap();
        let mut records = ClipboardRecordShortcuts::default();
        records.pin.binding = Some(old_record.clone());
        records.pin.enabled = false;
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.pin = Some(old_window.clone());
        upgrade_legacy_pin_defaults(&mut records, &mut translation, None);
        assert_eq!(records.pin.binding, Some(record_pin.clone()));
        assert!(!records.pin.enabled);
        assert_eq!(translation.pin, Some(window_pin.clone()));

        records.pin.binding = Some(KeyBinding::new("KeyJ", &["alt"]));
        translation.pin = Some(old_window.clone());
        upgrade_legacy_pin_defaults(&mut records, &mut translation, None);
        assert_eq!(records.pin.binding, Some(KeyBinding::new("KeyJ", &["alt"])));
        assert_eq!(translation.pin, Some(window_pin.clone()));

        records.pin.binding = Some(old_record.clone());
        translation.pin = Some(KeyBinding::new("KeyJ", &["alt", primary]));
        upgrade_legacy_pin_defaults(&mut records, &mut translation, None);
        assert_eq!(records.pin.binding, Some(record_pin.clone()));
        assert_eq!(
            translation.pin,
            Some(KeyBinding::new("KeyJ", &["alt", primary]))
        );

        records.pin.binding = None;
        translation.pin = Some(old_window.clone());
        upgrade_legacy_pin_defaults(&mut records, &mut translation, None);
        assert!(records.pin.binding.is_none());
        assert_eq!(translation.pin, Some(window_pin));

        records.pin.binding = Some(old_record.clone());
        records.note.binding = Some(record_pin);
        translation.pin = Some(old_window.clone());
        upgrade_legacy_pin_defaults(&mut records, &mut translation, None);
        assert_eq!(records.pin.binding, Some(old_record));
        assert_eq!(translation.pin, Some(old_window));
    }

    #[test]
    fn settings_shortcut_upgrade_preserves_existing_comma_assignment() {
        let mut old = serde_json::to_value(TranslationShortcuts::defaults("meta")).unwrap();
        let comma = old.as_object_mut().unwrap().remove("openSettings").unwrap();
        let load = |old: &serde_json::Value| {
            TranslationShortcuts::from_store(
                |key| (key == "translation_shortcuts").then(|| old.to_string()),
                "meta",
            )
        };
        assert_eq!(
            load(&old).open_settings,
            Some(KeyBinding::new("Comma", &["meta"]))
        );
        old["focusSearch"] = comma;
        let settings = load(&old);
        assert!(settings.open_settings.is_none());
        assert_eq!(
            settings.focus_search,
            Some(KeyBinding::new("Comma", &["meta"]))
        );
    }

    #[test]
    fn upgrades_shared_shortcuts_without_overwriting_existing_assignments() {
        let mut old = serde_json::to_value(TranslationShortcuts::defaults("meta")).unwrap();
        let custom_pin = KeyBinding::new("KeyJ", &["alt"]);
        old["pin"] = serde_json::to_value(&custom_pin).unwrap();
        old.as_object_mut().unwrap().remove("showShortcuts");
        old.as_object_mut().unwrap().remove("focusSearch");
        let load = |old: &serde_json::Value,
                    global: Option<KeyBinding>,
                    records: ClipboardRecordShortcuts| {
            TranslationShortcuts::from_store(
                |key| match key {
                    "translation_shortcuts" => Some(old.to_string()),
                    "clipboard_shortcut" => Some(serde_json::to_string(&global).unwrap()),
                    "clipboard_record_shortcuts" => Some(serde_json::to_string(&records).unwrap()),
                    _ => None,
                },
                "meta",
            )
        };
        let records = ClipboardRecordShortcuts::default();
        let restored = load(&old, None, records.clone());
        assert_eq!(restored.pin, Some(custom_pin));
        assert_eq!(
            restored.show_shortcuts,
            Some(KeyBinding::new("KeyK", &["meta"]))
        );
        assert_eq!(
            restored.focus_search,
            Some(KeyBinding::new("KeyF", &["meta"]))
        );

        let mut records = records;
        records.preview.binding = restored.focus_search.clone();
        let restored = load(&old, restored.show_shortcuts, records);
        assert!(restored.show_shortcuts.is_none());
        assert!(restored.focus_search.is_none());

        old["focusSearch"] = serde_json::Value::Null;
        old["toggleHistory"] = serde_json::to_value(KeyBinding::new("Slash", &["meta"])).unwrap();
        let restored = load(&old, None, ClipboardRecordShortcuts::default());
        assert!(restored.focus_search.is_none());
        assert_eq!(
            restored.show_shortcuts,
            Some(KeyBinding::new("KeyK", &["meta"]))
        );
    }

    #[test]
    fn open_and_autofill_can_share_a_key_but_cannot_share_other_actions() {
        use ShortcutAction::{OpenTranslation, Pin, Selection};
        let defaults = TranslationShortcuts::defaults("meta");
        let custom = Some(KeyBinding::new("F7", &[]));
        let next = assign_shortcut(&defaults, Selection, custom.clone(), None).unwrap();
        assert_eq!(next.get(OpenTranslation), defaults.get(OpenTranslation));
        let next = assign_shortcut(&next, OpenTranslation, custom.clone(), None).unwrap();
        assert_eq!(next.get(Selection), next.get(OpenTranslation));
        assert_eq!(
            assign_shortcut(&next, Pin, custom, None),
            Err("shortcut_conflict:openTranslation".into())
        );
        assert_eq!(next.restore_group(false, "meta", None).unwrap(), defaults);
    }

    #[test]
    fn clipboard_and_translation_respect_each_others_current_bindings() {
        let translations = TranslationShortcuts::defaults("meta");
        let new_clipboard = KeyBinding::new("KeyJ", &["control"]);
        assert_eq!(
            validate_clipboard_binding(KeyBinding::new("KeyT", &["meta"]), &translations),
            Err("shortcut_conflict:openTranslation".into())
        );
        assert_eq!(
            validate_clipboard_binding(new_clipboard.clone(), &translations),
            Ok(new_clipboard.clone())
        );
        assert_eq!(
            assign_shortcut(
                &translations,
                ShortcutAction::Selection,
                Some(new_clipboard.clone()),
                Some(&new_clipboard)
            ),
            Err("shortcut_clipboard".into())
        );
        assert!(assign_shortcut(
            &translations,
            ShortcutAction::Selection,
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
                ShortcutAction::Selection,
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
            records.set(ClipboardRecordAction::Preview, Some(close), None, &[]),
            Err("shortcut_reserved_close_window".into())
        );
        assert_eq!(serde_json::to_value(records).unwrap(), before);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn clears_only_reserved_bindings_when_loading_existing_shortcuts() {
        let close = KeyBinding::new("KeyW", &["meta"]);
        let mut translation = TranslationShortcuts::defaults("meta");
        translation.selection = Some(close.clone());
        translation.focus_search = Some(close.clone());
        translation.pin = Some(KeyBinding::new("KeyW", &["meta", "shift"]));
        let mut stored = serde_json::to_value(&translation).unwrap();
        stored.as_object_mut().unwrap().remove("openTranslation");
        let restored = TranslationShortcuts::from_store(
            |key| (key == "translation_shortcuts").then(|| stored.to_string()),
            "meta",
        );
        translation.selection = None;
        translation.open_translation = None;
        translation.focus_search = None;
        assert_eq!(restored, translation);

        let mut records = ClipboardRecordShortcuts::default();
        records.preview.binding = Some(close);
        records.preview.enabled = false;
        records.note.binding = Some(KeyBinding::new("KeyJ", &["alt"]));
        let restored =
            ClipboardRecordShortcuts::from_store(Some(serde_json::to_string(&records).unwrap()));
        records.preview.binding = None;
        assert_eq!(
            serde_json::to_value(restored).unwrap(),
            serde_json::to_value(records).unwrap()
        );
    }

    #[test]
    fn rejects_duplicate_shortcuts_but_allows_local_editing_combinations() {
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
                ShortcutAction::Pin,
                Some(binding),
                Some(&clipboard_binding())
            )
            .is_ok());
        }
        assert_eq!(
            assign_shortcut(
                &shortcuts,
                ShortcutAction::ShowShortcuts,
                Some(KeyBinding::new("Backquote", &["control"])),
                Some(&clipboard_binding())
            )
            .unwrap_err(),
            "shortcut_clipboard"
        );
        assert_eq!(
            assign_shortcut(
                &shortcuts,
                ShortcutAction::Pin,
                Some(KeyBinding::new("KeyF", &["meta"])),
                Some(&clipboard_binding())
            )
            .unwrap_err(),
            "shortcut_conflict:focusSearch"
        );
        let shift_only = KeyBinding::new("KeyP", &["shift"]);
        assert_eq!(
            assign_shortcut(
                &shortcuts,
                ShortcutAction::Pin,
                Some(shift_only.clone()),
                Some(&clipboard_binding())
            )
            .unwrap()
            .pin,
            Some(shift_only)
        );
        let cleared = assign_shortcut(
            &shortcuts,
            ShortcutAction::ShowShortcuts,
            None,
            Some(&clipboard_binding()),
        )
        .unwrap();
        assert_eq!(cleared.show_shortcuts, None);
        let rebound = assign_shortcut(
            &shortcuts,
            ShortcutAction::Selection,
            Some(KeyBinding::new("KeyJ", &["alt", "meta"])),
            Some(&clipboard_binding()),
        )
        .unwrap();
        assert_eq!(
            rebound.selection,
            Some(KeyBinding::new("KeyJ", &["alt", "meta"]))
        );
    }

    #[test]
    fn restore_global_window_and_records_subsets_are_scoped_and_validate_conflicts() {
        use ClipboardRecordAction::Preview;
        use ShortcutAction::{FocusSearch, OpenTranslation, Pin, Selection};

        let mut records = ClipboardRecordShortcuts::default();
        records
            .set(Preview, Some(KeyBinding::new("KeyY", &["alt"])), None, &[])
            .unwrap();
        records.set(Preview, None, Some(false), &[]).unwrap();

        let records_restored = records.restore_records().unwrap();
        assert_eq!(
            records_restored.preview.binding,
            ClipboardRecordShortcuts::default().preview.binding
        );
        assert!(records_restored.preview.enabled);

        // TranslationShortcuts::restore_actions restores only the requested subset.
        let mut translation = TranslationShortcuts::defaults("meta");
        translation.selection = Some(KeyBinding::new("F7", &[]));
        translation.open_translation = Some(KeyBinding::new("F8", &[]));
        translation.focus_search = Some(KeyBinding::new("KeyU", &["meta"]));

        let only_global = translation
            .restore_actions(&[OpenTranslation, Selection], "meta", None)
            .unwrap();
        assert_eq!(
            only_global.selection,
            Some(KeyBinding::new("KeyT", &["meta"]))
        );
        assert_eq!(
            only_global.open_translation,
            Some(KeyBinding::new("KeyT", &["meta"]))
        );
        assert_eq!(
            only_global.focus_search,
            Some(KeyBinding::new("KeyU", &["meta"]))
        );
        assert_eq!(only_global.pin, Some(KeyBinding::new("KeyP", &["meta"])));

        let only_window = translation
            .restore_actions(
                &[
                    FocusSearch,
                    Pin,
                    ShortcutAction::ShowShortcuts,
                    ShortcutAction::OpenSettings,
                ],
                "meta",
                None,
            )
            .unwrap();
        assert_eq!(
            only_window.focus_search,
            Some(KeyBinding::new("KeyF", &["meta"]))
        );
        assert_eq!(only_window.selection, Some(KeyBinding::new("F7", &[])));
        assert_eq!(
            only_window.open_translation,
            Some(KeyBinding::new("F8", &[]))
        );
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
            for action in [ShortcutAction::OpenTranslation, ShortcutAction::Selection] {
                assert_eq!(
                    assign_shortcut(&shortcuts, action, Some(bare.clone()), None),
                    Err("shortcut_global_modifier".into())
                );
            }
        }
        assert!(validate_clipboard_binding(KeyBinding::new("F6", &[]), &shortcuts).is_ok());
        assert!(assign_shortcut(
            &shortcuts,
            ShortcutAction::Selection,
            Some(KeyBinding::new("F8", &[])),
            None
        )
        .is_ok());
        assert!(validate_clipboard_binding(KeyBinding::new("KeyL", &["alt"]), &shortcuts).is_ok());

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
        assert_eq!(loaded.selection, None);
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
}
