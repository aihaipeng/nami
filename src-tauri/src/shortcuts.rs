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
            open_translation: Some(KeyBinding::new("KeyT", &["alt"])),
            screenshot_translation: Some(KeyBinding::new("KeyS", &["alt"])),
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
        matches!(
            self,
            Self::PastePlain | Self::Translate | Self::Pin | Self::Favorite | Self::Delete
        )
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
            translation.overlaps_record_action(action)
                && shortcut
                    .binding
                    .as_ref()
                    .is_some_and(|key| same_binding(key, binding))
        })
    }

    fn slot(&self, action: ClipboardRecordAction) -> &RecordShortcut {
        match action {
            ClipboardRecordAction::Preview => &self.preview,
            ClipboardRecordAction::Note => &self.note,
            ClipboardRecordAction::OpenTarget => &self.open_target,
            ClipboardRecordAction::Translate => &self.translate,
            ClipboardRecordAction::Favorite => &self.favorite,
            ClipboardRecordAction::Pin => &self.pin,
            ClipboardRecordAction::Delete => &self.delete,
            ClipboardRecordAction::PastePlain => &self.paste_plain,
        }
    }

    fn slot_mut(&mut self, action: ClipboardRecordAction) -> &mut RecordShortcut {
        match action {
            ClipboardRecordAction::Preview => &mut self.preview,
            ClipboardRecordAction::Note => &mut self.note,
            ClipboardRecordAction::OpenTarget => &mut self.open_target,
            ClipboardRecordAction::Translate => &mut self.translate,
            ClipboardRecordAction::Favorite => &mut self.favorite,
            ClipboardRecordAction::Pin => &mut self.pin,
            ClipboardRecordAction::Delete => &mut self.delete,
            ClipboardRecordAction::PastePlain => &mut self.paste_plain,
        }
    }

    pub fn set(
        &mut self,
        action: ClipboardRecordAction,
        binding: Option<KeyBinding>,
        enabled: Option<bool>,
        globals: &[Option<&KeyBinding>],
    ) -> Result<(), String> {
        if !action.is_customizable() || (binding.is_some() && enabled.is_some()) {
            return Err("invalid_argument".into());
        }
        let next = binding.map(normalize_binding).transpose()?;
        let current_binding = self.slot(action).binding.as_ref();
        if let Some(value) = next
            .as_ref()
            .or_else(|| enabled.filter(|value| *value).and(current_binding))
        {
            validate_window_reservation(value)?;
            validate_quick_paste_reservation(value)?;
            if action == ClipboardRecordAction::PastePlain
                && (matches!(value.code.as_str(), "Escape" | "Tab")
                    || cfg!(target_os = "macos")
                        && value.code == "KeyV"
                        && (value.modifiers == ["meta"] || value.modifiers == ["shift", "meta"]))
            {
                return Err("shortcut_reserved_record_menu".into());
            }
            validate_fixed_builtin_reservation(value, false)?;
            if self.conflicts(value, Some(action))
                || globals
                    .iter()
                    .flatten()
                    .any(|global| same_binding(value, global))
            {
                return Err("shortcut_clipboard_panel".into());
            }
        }
        let current = self.slot_mut(action);
        if let Some(enabled) = enabled {
            current.enabled = enabled;
        } else {
            current.binding = next;
        }
        Ok(())
    }

    pub fn from_store(value: Option<String>) -> Self {
        let defaults = Self::default();
        value
            .and_then(|value| {
                let value: serde_json::Value = serde_json::from_str(&value).ok()?;
                let mut shortcuts = serde_json::from_value::<Self>(value.clone()).ok()?;
                // Fixed clipboard shortcuts always stay on their defaults and remain enabled.
                shortcuts.preview = defaults.preview.clone();
                shortcuts.note = defaults.note.clone();
                shortcuts.open_target = defaults.open_target.clone();
                // Missing defaults must not displace any saved customizable binding.
                for (key, action) in [
                    ("pastePlain", ClipboardRecordAction::PastePlain),
                    ("translate", ClipboardRecordAction::Translate),
                    ("pin", ClipboardRecordAction::Pin),
                    ("favorite", ClipboardRecordAction::Favorite),
                    ("delete", ClipboardRecordAction::Delete),
                ] {
                    if value.get(key).is_none() {
                        let binding = shortcuts.slot(action).binding.clone();
                        if binding
                            .as_ref()
                            .is_some_and(|binding| shortcuts.conflicts(binding, Some(action)))
                        {
                            shortcuts.slot_mut(action).binding = None;
                        }
                    }
                }
                for action in CUSTOMIZABLE_RECORD_ACTIONS {
                    let invalid = shortcuts
                        .slot(action)
                        .binding
                        .as_ref()
                        .is_some_and(|binding| {
                            normalize_binding(binding.clone()).is_err()
                                || is_native_close_binding(binding)
                                || validate_quick_paste_reservation(binding).is_err()
                                || validate_fixed_builtin_reservation(binding, false).is_err()
                                || shortcuts.conflicts_with_fixed(binding)
                        });
                    if invalid {
                        let fallback = defaults.slot(action).binding.clone();
                        let next = fallback
                            .filter(|candidate| !shortcuts.conflicts(candidate, Some(action)));
                        shortcuts.slot_mut(action).binding = next;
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
            .unwrap_or(defaults)
    }

    fn conflicts_with_fixed(&self, binding: &KeyBinding) -> bool {
        [
            ClipboardRecordAction::Preview,
            ClipboardRecordAction::Note,
            ClipboardRecordAction::OpenTarget,
        ]
        .into_iter()
        .any(|fixed| {
            self.slot(fixed)
                .binding
                .as_ref()
                .is_some_and(|key| same_binding(key, binding))
        })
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
    let next_open = KeyBinding::new("KeyT", &["alt"]);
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
    if records
        .translate
        .binding
        .as_ref()
        .is_some_and(|key| same_binding(key, &legacy_shifted_record))
    {
        let reserved = std::iter::once(clipboard)
            .chain(
                translation
                    .bindings_for_record(ClipboardRecordAction::Translate)
                    .map(Some),
            )
            .collect::<Vec<_>>();
        let _ = records.set(
            ClipboardRecordAction::Translate,
            Some(next_record),
            None,
            &reserved,
        );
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

    // Always enforce fixed window & fixed clipboard bindings.
    for action in [
        ShortcutAction::Pin,
        ShortcutAction::ShowShortcuts,
        ShortcutAction::FocusSearch,
        ShortcutAction::OpenSettings,
    ] {
        translation.set(action, default_translation.get(action).cloned());
    }
    records.preview = default_records.preview.clone();
    records.note = default_records.note.clone();
    records.open_target = default_records.open_target.clone();

    // Heal clipboard global shortcut if it collides with fixed window/record/builtin shortcuts.
    if clipboard.as_ref().is_some_and(|binding| {
        validate_clipboard_binding(binding.clone(), translation).is_err()
            || validate_quick_paste_reservation(binding).is_err()
            || records.conflicts_with_fixed(binding)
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
                || records.conflicts_with_fixed(binding)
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
                || records.conflicts_with_fixed(binding)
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

    // Heal customizable clipboard record shortcuts if any collide with fixed or global shortcuts.
    for action in CUSTOMIZABLE_RECORD_ACTIONS {
        let current = records.slot(action).binding.clone();
        let reserved: Vec<Option<&KeyBinding>> = std::iter::once(clipboard.as_ref())
            .chain(translation.bindings_for_record(action).map(Some))
            .collect();
        let invalid = current.as_ref().is_some_and(|binding| {
            validate_window_reservation(binding).is_err()
                || validate_quick_paste_reservation(binding).is_err()
                || validate_fixed_builtin_reservation(binding, false).is_err()
                || records.conflicts(binding, Some(action))
                || reserved
                    .iter()
                    .flatten()
                    .any(|global| same_binding(binding, global))
        });
        if invalid {
            let fallback = default_records.slot(action).binding.clone().filter(|key| {
                !records.conflicts(key, Some(action))
                    && !reserved
                        .iter()
                        .flatten()
                        .any(|global| same_binding(key, global))
            });
            records.slot_mut(action).binding = fallback;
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
    ShortcutAction::ScreenshotTranslation,
    ShortcutAction::Pin,
    ShortcutAction::ShowShortcuts,
    ShortcutAction::FocusSearch,
    ShortcutAction::OpenSettings,
];

const CUSTOMIZABLE_RECORD_ACTIONS: [ClipboardRecordAction; 5] = [
    ClipboardRecordAction::PastePlain,
    ClipboardRecordAction::Translate,
    ClipboardRecordAction::Pin,
    ClipboardRecordAction::Favorite,
    ClipboardRecordAction::Delete,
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
        && binding.modifiers.is_empty()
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
        )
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
        use ClipboardRecordAction::{Delete, PastePlain};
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
                .bindings_for_record(Delete)
                .any(|used| used == &key));
            translation = TranslationShortcuts::defaults("meta");
        }
        records.set(PastePlain, None, None, &[]).unwrap();
        records.set(Delete, Some(key.clone()), None, &[]).unwrap();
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
        stored["delete"] = serde_json::json!({
            "binding": {"code": "KeyJ", "modifiers": []},
            "enabled": false
        });
        assert!(serde_json::from_value::<ClipboardRecordAction>("switchCategory".into()).is_err());
        let loaded = ClipboardRecordShortcuts::from_store(Some(stored.to_string()));
        assert_eq!(loaded.delete.binding, Some(KeyBinding::new("KeyJ", &[])));
        assert!(!loaded.delete.enabled);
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

    #[test]
    fn quick_translate_and_clipboard_translate_defaults_are_distinct_and_strictly_exclusive() {
        use ClipboardRecordAction::{Favorite, Translate};
        use ShortcutAction::{FocusSearch, OpenTranslation};
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let quick_key = KeyBinding::new("KeyT", &["alt"]);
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
    fn upgrade_legacy_translate_defaults_migrates_only_legacy_pairs_when_target_is_free() {
        use ClipboardRecordAction::Translate;
        let primary = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "control"
        };
        let legacy_open = KeyBinding::new("KeyT", &[primary]);
        let next_open = KeyBinding::new("KeyT", &["alt"]);
        let next_record = KeyBinding::new("KeyT", &[primary]);
        let legacy_shifted = if primary == "meta" {
            KeyBinding::new("KeyT", &["shift", "meta"])
        } else {
            KeyBinding::new("KeyT", &["control", "shift"])
        };

        // Both on legacy defaults (⌘T + ⌘T on macOS) migrate Quick Translate to ⌥T.
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.open_translation = Some(legacy_open.clone());
        let mut records = ClipboardRecordShortcuts::default();
        upgrade_legacy_translate_defaults(&mut records, &mut translation, None);
        assert_eq!(translation.open_translation.as_ref(), Some(&next_open));
        assert_eq!(records.translate.binding.as_ref(), Some(&next_record));

        // Legacy shifted record default + legacy open default migrate both.
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.open_translation = Some(legacy_open.clone());
        let mut records = ClipboardRecordShortcuts::default();
        records
            .set(Translate, Some(legacy_shifted.clone()), None, &[])
            .unwrap();
        upgrade_legacy_translate_defaults(&mut records, &mut translation, None);
        assert_eq!(translation.open_translation.as_ref(), Some(&next_open));
        assert_eq!(records.translate.binding.as_ref(), Some(&next_record));

        // Customized record binding leaves Quick Translate untouched.
        let custom_record = KeyBinding::new("KeyJ", &[primary]);
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.open_translation = Some(legacy_open.clone());
        let mut records = ClipboardRecordShortcuts::default();
        records
            .set(Translate, Some(custom_record.clone()), None, &[])
            .unwrap();
        upgrade_legacy_translate_defaults(&mut records, &mut translation, None);
        assert_eq!(translation.open_translation.as_ref(), Some(&legacy_open));
        assert_eq!(records.translate.binding.as_ref(), Some(&custom_record));

        // Occupied target (⌥T taken by another customizable shortcut) skips migration safely.
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.open_translation = Some(legacy_open.clone());
        let mut records = ClipboardRecordShortcuts::default();
        records
            .set(
                ClipboardRecordAction::Delete,
                Some(next_open.clone()),
                None,
                &[],
            )
            .unwrap();
        upgrade_legacy_translate_defaults(&mut records, &mut translation, None);
        assert_eq!(translation.open_translation.as_ref(), Some(&legacy_open));
        assert_eq!(records.translate.binding.as_ref(), Some(&next_record));

        // Occupied clipboard global shortcut skips migration safely.
        let mut translation = TranslationShortcuts::defaults(primary);
        translation.open_translation = Some(legacy_open.clone());
        let mut records = ClipboardRecordShortcuts::default();
        records
            .set(Translate, Some(legacy_shifted.clone()), None, &[])
            .unwrap();
        upgrade_legacy_translate_defaults(&mut records, &mut translation, Some(&next_open));
        assert_eq!(translation.open_translation.as_ref(), Some(&legacy_open));
        assert_eq!(records.translate.binding.as_ref(), Some(&legacy_shifted));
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
        // Fixed preview & note are always reset to defaults; customizable pin is preserved.
        assert_eq!(
            saved["preview"],
            serde_json::to_value(&defaults.preview).unwrap()
        );
        assert_eq!(saved["note"], serde_json::to_value(&defaults.note).unwrap());
        assert_eq!(saved["pin"], old["pin"]);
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
        old["delete"] =
            serde_json::json!({"binding":{"code":"KeyJ","modifiers":[]},"enabled":false});
        let restored = ClipboardRecordShortcuts::from_store(Some(old.to_string()));
        assert_eq!(restored.delete.binding, Some(KeyBinding::new("KeyJ", &[])));
        assert!(!restored.delete.enabled);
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
        let defaults = ClipboardRecordShortcuts::default();
        let mut old = serde_json::to_value(&defaults).unwrap();
        old["switchView"] =
            serde_json::json!({"binding":{"code":"Tab","modifiers":[]},"enabled":true});
        old["favorite"] = serde_json::json!({
            "binding":{"code":"KeyC","modifiers":["alt"]},"enabled":false
        });
        old["copyRecord"] = old["favorite"].clone();
        old["copyRecord"]["enabled"] = true.into();
        assert!(serde_json::from_value::<ClipboardRecordAction>("copyRecord".into()).is_err());
        let restored = ClipboardRecordShortcuts::from_store(Some(old.to_string()));
        assert_eq!(
            serde_json::to_value(&restored.favorite).unwrap(),
            old["favorite"]
        );
        assert_eq!(
            serde_json::to_value(&restored.note).unwrap(),
            serde_json::to_value(&defaults.note).unwrap()
        );
        assert!(serde_json::to_value(&restored)
            .unwrap()
            .get("copyRecord")
            .is_none());
        let reset = restored.restore_clipboard().unwrap();
        let saved = serde_json::to_value(&reset).unwrap();
        assert!(saved.get("switchView").is_none());
        assert!(saved.get("copyRecord").is_none());
        assert_eq!(saved["favorite"], old["favorite"]);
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
        // Legacy custom pin using note's fixed default key gets healed back to pin default.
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
    fn plain_and_shift_only_shortcuts_survive_reload_and_navigation_reset_is_scoped() {
        use ClipboardRecordAction::*;
        let mut shortcuts = ClipboardRecordShortcuts::default();
        for (action, code, modifiers) in [
            (Delete, "Backspace", &["alt"][..]),
            (PastePlain, "KeyK", &["alt"][..]),
        ] {
            shortcuts
                .set(action, Some(KeyBinding::new(code, modifiers)), None, &[])
                .unwrap();
        }
        shortcuts.set(Delete, None, Some(false), &[]).unwrap();
        let saved = serde_json::to_value(&shortcuts).unwrap();
        let restored = ClipboardRecordShortcuts::from_store(Some(saved.to_string()));
        assert_eq!(serde_json::to_value(&restored).unwrap(), saved);
        let reset = restored.restore_general().unwrap();
        assert_eq!(
            reset.delete.binding,
            ClipboardRecordShortcuts::default().delete.binding
        );
        assert!(reset.delete.enabled);
        assert_eq!(
            reset.paste_plain.binding,
            Some(KeyBinding::new("KeyK", &["alt"]))
        );
        let mut restored = restored;
        let custom_delete = KeyBinding::new("KeyJ", &[]);
        restored
            .set(Delete, Some(custom_delete.clone()), None, &[])
            .unwrap();
        assert_eq!(
            restored.restore_clipboard().unwrap().delete.binding,
            Some(custom_delete)
        );
    }

    #[test]
    fn defaults_follow_the_platform_modifier_and_keep_current_bindings() {
        let shortcuts = TranslationShortcuts::defaults("meta");
        assert_eq!(
            shortcuts.open_translation,
            Some(KeyBinding::new("KeyT", &["alt"]))
        );
        assert_eq!(
            TranslationShortcuts::defaults("control").open_translation,
            Some(KeyBinding::new("KeyT", &["alt"]))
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
            Some(KeyBinding::new("KeyT", &["alt"]))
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
            validate_clipboard_binding(KeyBinding::new("KeyT", &["alt"]), &translations),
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
            Err("shortcut_reserved_close_window".into())
        );
        assert_eq!(
            records.set(
                ClipboardRecordAction::Preview,
                Some(KeyBinding::new("KeyJ", &["alt"])),
                None,
                &[]
            ),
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
        let default_delete = records.delete.binding.clone();
        records.delete.binding = Some(close);
        records.delete.enabled = false;
        records.favorite.binding = Some(KeyBinding::new("KeyJ", &["alt"]));
        let restored =
            ClipboardRecordShortcuts::from_store(Some(serde_json::to_string(&records).unwrap()));
        records.delete.binding = default_delete;
        assert_eq!(
            serde_json::to_value(restored).unwrap(),
            serde_json::to_value(records).unwrap()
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
    fn restore_global_window_and_records_subsets_are_scoped_and_validate_conflicts() {
        use ClipboardRecordAction::Delete;
        use ShortcutAction::OpenTranslation;

        let mut records = ClipboardRecordShortcuts::default();
        records
            .set(Delete, Some(KeyBinding::new("KeyY", &["alt"])), None, &[])
            .unwrap();
        records.set(Delete, None, Some(false), &[]).unwrap();

        let records_restored = records.restore_records().unwrap();
        assert_eq!(
            records_restored.delete.binding,
            ClipboardRecordShortcuts::default().delete.binding
        );
        assert!(records_restored.delete.enabled);

        // TranslationShortcuts::restore_actions restores Quick Translate and keeps fixed window defaults.
        let mut translation = TranslationShortcuts::defaults("meta");
        translation.open_translation = Some(KeyBinding::new("F8", &[]));

        let only_global = translation
            .restore_actions(&[OpenTranslation], "meta", None)
            .unwrap();
        assert_eq!(
            only_global.open_translation,
            Some(KeyBinding::new("KeyT", &["alt"]))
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
            Some(KeyBinding::new("KeyS", &["alt"]))
        );
        // Conflicts with Quick Translate default (Alt+KeyT) are rejected.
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
        // Upgrading stored JSON without screenshotTranslation fills Alt+KeyS when free,
        // or clears it if openTranslation already occupies Alt+KeyS.
        let legacy_free = serde_json::json!({
            "openTranslation": { "code": "KeyT", "modifiers": ["alt"] },
            "pin": { "code": "KeyP", "modifiers": ["meta"] }
        })
        .to_string();
        let upgraded_free = TranslationShortcuts::from_store(
            |key| (key == "translation_shortcuts").then(|| legacy_free.clone()),
            "meta",
        );
        assert_eq!(
            upgraded_free.screenshot_translation,
            Some(KeyBinding::new("KeyS", &["alt"]))
        );
        let legacy_taken = serde_json::json!({
            "openTranslation": { "code": "KeyS", "modifiers": ["alt"] },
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
