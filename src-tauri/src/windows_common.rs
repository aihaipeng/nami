//! Cross-platform window helpers shared by the macOS native host (`windows.rs`)
//! and the portable / Windows host (`portable_windows.rs`).

use crate::AppState;
use tauri::{AppHandle, Manager};

pub(crate) fn settings_title(app: &AppHandle) -> &'static str {
    let locale = nami::lock_or_recover(&app.state::<AppState>().locale).clone();
    if crate::tray_menu::is_zh_locale(&locale) {
        "Nami · 设置"
    } else {
        "Nami · Settings"
    }
}

pub(crate) fn settings_initial_height_for_page(page: Option<&str>) -> f64 {
    match page {
        Some("appearance" | "smartViews") => {
            if cfg!(target_os = "windows") {
                784.0
            } else {
                832.0
            }
        }
        Some("clipboard" | "capture" | "interaction") => 818.0,
        Some("ignore" | "privacy" | "ignoredTypes" | "ignoredRegex") => 560.0,
        Some("translation" | "translationPage") => 570.0,
        Some("data" | "storage") => 487.0,
        Some("about") => 500.0,
        _ => {
            if cfg!(target_os = "windows") {
                478.0
            } else {
                571.0
            }
        }
    }
}
