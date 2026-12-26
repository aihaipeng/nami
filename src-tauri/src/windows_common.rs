//! Cross-platform window helpers shared by the macOS native host (`windows.rs`)
//! and the portable / Windows host (`portable_windows.rs`).

use crate::AppState;
use tauri::{AppHandle, Manager};

pub(crate) fn settings_title(app: &AppHandle) -> &'static str {
    let locale = nami::lock_or_recover(&app.state::<AppState>().locale).clone();
    settings_title_for_locale(&locale)
}

fn settings_title_for_locale(locale: &str) -> &'static str {
    if cfg!(target_os = "windows") {
        let _ = locale;
        "Nami"
    } else if crate::tray_menu::is_zh_locale(locale) {
        "Nami · 设置"
    } else {
        "Nami · Settings"
    }
}

pub(crate) fn settings_initial_height_for_page(page: Option<&str>) -> f64 {
    if cfg!(target_os = "windows") {
        // Windows uses the native OS titlebar (no 38px virtual `.settings-titlebar`),
        // omits macOS-only System Permissions (~55px on General), and omits Recent Copy
        // in Menu Bar (~40px on Appearance). Mirrors `WINDOWS_SETTINGS_PAGE_HEIGHTS`.
        match page {
            Some("appearance" | "smartViews") => 754.0,
            Some("clipboard" | "capture" | "interaction") => 780.0,
            Some("ignore" | "privacy" | "ignoredTypes" | "ignoredRegex") => 522.0,
            Some("translation" | "translationPage") => 532.0,
            Some("data" | "storage") => 449.0,
            Some("about") => 462.0,
            _ => 478.0,
        }
    } else {
        match page {
            Some("appearance" | "smartViews") => 832.0,
            Some("clipboard" | "capture" | "interaction") => 818.0,
            Some("ignore" | "privacy" | "ignoredTypes" | "ignoredRegex") => 560.0,
            Some("translation" | "translationPage") => 570.0,
            Some("data" | "storage") => 487.0,
            Some("about") => 500.0,
            _ => 571.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::settings_title_for_locale;

    #[test]
    fn settings_window_title_uses_plain_nami_on_windows() {
        if cfg!(target_os = "windows") {
            assert_eq!(settings_title_for_locale("en"), "Nami");
            assert_eq!(settings_title_for_locale("zh-CN"), "Nami");
        } else {
            assert_eq!(settings_title_for_locale("en"), "Nami · Settings");
            assert_eq!(settings_title_for_locale("zh-CN"), "Nami · 设置");
        }
    }
}
