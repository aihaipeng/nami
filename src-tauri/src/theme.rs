use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::sync::atomic::{AtomicU16, AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeSurfacePalette {
    pub gradient_top: [f64; 3],
    pub gradient_bottom: [f64; 3],
    pub ink: [f64; 3],
    pub surface: [f64; 3],
    pub checkerboard_a: [u8; 4],
    pub checkerboard_b: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuiltinTheme {
    pub id: &'static str,
    pub light: ThemeSurfacePalette,
    pub dark: ThemeSurfacePalette,
}

include!(concat!(env!("OUT_DIR"), "/builtin_themes.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThemeId(u16);

impl Default for ThemeId {
    fn default() -> Self {
        Self(DEFAULT_THEME_INDEX)
    }
}

impl ThemeId {
    pub fn as_str(self) -> &'static str {
        BUILTIN_THEMES[self.0 as usize].id
    }

    pub fn as_u16(self) -> u16 {
        self.0
    }

    pub fn from_u16(raw: u16) -> Self {
        if (raw as usize) < BUILTIN_THEMES.len() {
            Self(raw)
        } else {
            Self::default()
        }
    }

    pub fn parse_exact(value: &str) -> Option<Self> {
        BUILTIN_THEMES
            .iter()
            .position(|theme| theme.id == value)
            .map(|idx| Self(idx as u16))
    }

    pub fn parse(value: Option<&str>) -> Self {
        value.and_then(Self::parse_exact).unwrap_or_default()
    }

    pub fn palette(self, dark: bool) -> &'static ThemeSurfacePalette {
        let theme = &BUILTIN_THEMES[self.0 as usize];
        if dark {
            &theme.dark
        } else {
            &theme.light
        }
    }

    pub fn all() -> &'static [BuiltinTheme] {
        BUILTIN_THEMES
    }
}

impl Serialize for ThemeId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ThemeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::parse_exact(&value)
            .ok_or_else(|| de::Error::custom(format!("unknown theme id: {value}")))
    }
}

static ACTIVE_THEME: AtomicU16 = AtomicU16::new(DEFAULT_THEME_INDEX);

pub const DEFAULT_WINDOW_OPACITY: u8 = 72;
pub const DEFAULT_WALLPAPER_OPACITY: u8 = 45;
pub const MIN_WINDOW_OPACITY: u8 = 0;
pub const MAX_WINDOW_OPACITY: u8 = 100;

static WINDOW_OPACITY: AtomicU8 = AtomicU8::new(DEFAULT_WINDOW_OPACITY);

pub fn active_theme() -> ThemeId {
    ThemeId::from_u16(ACTIVE_THEME.load(Ordering::Relaxed))
}

pub fn set_active_theme(theme: ThemeId) {
    ACTIVE_THEME.store(theme.as_u16(), Ordering::SeqCst);
}

pub fn normalize_window_opacity(value: u8) -> u8 {
    value.clamp(MIN_WINDOW_OPACITY, MAX_WINDOW_OPACITY)
}

pub fn parse_window_opacity(stored: Option<&str>) -> u8 {
    stored
        .and_then(|value| value.trim().parse::<u8>().ok())
        .filter(|value| *value <= MAX_WINDOW_OPACITY)
        .unwrap_or(DEFAULT_WINDOW_OPACITY)
}

pub fn active_window_opacity() -> u8 {
    WINDOW_OPACITY.load(Ordering::Relaxed)
}

pub fn set_active_window_opacity(opacity: u8) {
    WINDOW_OPACITY.store(normalize_window_opacity(opacity), Ordering::SeqCst);
}

pub fn parse_theme_opacities(
    stored_map: Option<&str>,
    legacy_opacity: Option<&str>,
    active_builtin: ThemeId,
) -> std::collections::BTreeMap<String, u8> {
    let mut map = std::collections::BTreeMap::new();
    if let Some(raw) = stored_map {
        if let Ok(parsed) = serde_json::from_str::<std::collections::BTreeMap<String, u8>>(raw) {
            for (key, value) in parsed {
                if ThemeId::parse_exact(&key).is_some() && value <= MAX_WINDOW_OPACITY {
                    map.insert(key, value);
                }
            }
        }
        return map;
    }
    if let Some(raw) = legacy_opacity {
        let value = parse_window_opacity(Some(raw));
        if value != DEFAULT_WINDOW_OPACITY {
            map.insert(active_builtin.as_str().to_owned(), value);
        }
    }
    map
}

pub fn opacity_for_builtin(map: &std::collections::BTreeMap<String, u8>, theme: ThemeId) -> u8 {
    map.get(theme.as_str())
        .copied()
        .map(normalize_window_opacity)
        .unwrap_or(DEFAULT_WINDOW_OPACITY)
}

pub fn serialize_theme_opacities(map: &std::collections::BTreeMap<String, u8>) -> String {
    serde_json::to_string(map).unwrap_or_else(|_| "{}".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_id_parses_all_builtin_themes_and_falls_back_to_default() {
        assert_eq!(ThemeId::default().as_str(), DEFAULT_THEME_ID);
        assert_eq!(ThemeId::parse(None), ThemeId::default());
        assert_eq!(ThemeId::parse(Some("unknown-theme")), ThemeId::default());
        assert_eq!(ThemeId::parse(Some("fjord")), ThemeId::default());
        assert_eq!(ThemeId::parse(Some("moss")), ThemeId::default());

        for expected in ["nebula", "lunar", "sakura", "dune"] {
            let parsed = ThemeId::parse_exact(expected).expect("builtin theme should exist");
            assert_eq!(parsed.as_str(), expected);
            let encoded = serde_json::to_string(&parsed).unwrap();
            assert_eq!(encoded, format!("\"{expected}\""));
            let decoded: ThemeId = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, parsed);
        }

        assert!(serde_json::from_str::<ThemeId>("\"invalid\"").is_err());
        assert!(serde_json::from_str::<ThemeId>("\"fjord\"").is_err());
        assert!(serde_json::from_str::<ThemeId>("\"moss\"").is_err());
        assert_eq!(ThemeId::all().len(), 4);
    }

    #[test]
    fn nebula_palette_matches_exact_dawn_and_midnight_colors() {
        let nebula = ThemeId::parse_exact("nebula").unwrap();
        let light = nebula.palette(false);
        assert_eq!(light.gradient_top, [1.0, 241.0 / 255.0, 247.0 / 255.0]);
        assert_eq!(light.gradient_bottom, [208.0 / 255.0, 193.0 / 255.0, 1.0]);
        assert_eq!(light.ink, [18.0 / 255.0, 0.0, 50.0 / 255.0]);
        assert_eq!(light.surface, [243.0 / 255.0, 237.0 / 255.0, 242.0 / 255.0]);

        let dark = nebula.palette(true);
        assert_eq!(dark.gradient_top, [7.0 / 255.0, 0.0, 52.0 / 255.0]);
        assert_eq!(dark.gradient_bottom, [17.0 / 255.0, 0.0, 91.0 / 255.0]);
        assert_eq!(dark.ink, [250.0 / 255.0, 240.0 / 255.0, 1.0]);
        assert_eq!(dark.surface, [37.0 / 255.0, 34.0 / 255.0, 54.0 / 255.0]);
    }

    #[test]
    fn active_theme_round_trips_and_restores_default() {
        let original = active_theme();
        let lunar = ThemeId::parse_exact("lunar").unwrap();
        set_active_theme(lunar);
        assert_eq!(active_theme(), lunar);
        set_active_theme(original);
        assert_eq!(active_theme(), original);
    }

    #[test]
    fn window_opacity_parses_valid_range_and_round_trips() {
        assert_eq!(parse_window_opacity(None), DEFAULT_WINDOW_OPACITY);
        assert_eq!(
            parse_window_opacity(Some("invalid")),
            DEFAULT_WINDOW_OPACITY
        );
        assert_eq!(parse_window_opacity(Some("101")), DEFAULT_WINDOW_OPACITY);
        assert_eq!(parse_window_opacity(Some("-1")), DEFAULT_WINDOW_OPACITY);
        assert_eq!(parse_window_opacity(Some("0")), 0);
        assert_eq!(parse_window_opacity(Some("72")), 72);
        assert_eq!(parse_window_opacity(Some(" 100 ")), 100);

        let original = active_window_opacity();
        set_active_window_opacity(45);
        assert_eq!(active_window_opacity(), 45);
        set_active_window_opacity(150);
        assert_eq!(active_window_opacity(), MAX_WINDOW_OPACITY);
        set_active_window_opacity(original);
        assert_eq!(active_window_opacity(), original);
    }

    #[test]
    fn theme_opacities_parse_filter_and_migrate_legacy_value() {
        let lunar = ThemeId::parse_exact("lunar").unwrap();
        let nebula = ThemeId::parse_exact("nebula").unwrap();
        let sakura = ThemeId::parse_exact("sakura").unwrap();

        assert!(parse_theme_opacities(None, None, lunar).is_empty());
        assert!(parse_theme_opacities(None, Some("72"), lunar).is_empty());

        let migrated = parse_theme_opacities(None, Some("42"), nebula);
        assert_eq!(opacity_for_builtin(&migrated, nebula), 42);
        assert_eq!(
            opacity_for_builtin(&migrated, lunar),
            DEFAULT_WINDOW_OPACITY
        );

        let parsed = parse_theme_opacities(
            Some(r#"{"lunar":55,"nebula":101,"fjord":30,"sakura":88}"#),
            Some("42"),
            nebula,
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(opacity_for_builtin(&parsed, lunar), 55);
        assert_eq!(opacity_for_builtin(&parsed, sakura), 88);
        assert_eq!(opacity_for_builtin(&parsed, nebula), DEFAULT_WINDOW_OPACITY);

        let encoded = serialize_theme_opacities(&parsed);
        let round_trip = parse_theme_opacities(Some(&encoded), None, lunar);
        assert_eq!(round_trip, parsed);
    }
}
