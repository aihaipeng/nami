fn main() {
    generate_builtin_site_hosts();
    generate_builtin_themes();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-lib=framework=ServiceManagement");
        if std::env::var_os("CARGO_FEATURE_PORTABLE_UI").is_none() {
            println!("cargo:rustc-link-lib=framework=NaturalLanguage");
            build_apple_translation_bridge();
        }
    }

    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "app_snapshot",
            "translation_run",
            "translation_cancel",
            "translation_copy",
            "translation_screenshot_clear",
            "translation_screenshot_enlarge",
            "translation_screenshot_copy",
            "translation_screenshot_paste",
            "translation_engine_set",
            "translation_language_settings_open",
            "translation_preferences_set",
            "proxy_probe",
            "proxy_detect_system",
            "translation_shortcut_set",
            "translation_shortcuts_restore",
            "translation_shortcut_capture",
            "selection_take",
            "selection_present",
            "window_show",
            "window_hide",
            "settings_ready",
            "settings_close_complete",
            "window_pin",
            "records_details_toggle",
            "clipboard_details_select",
            "clipboard_key_forward",
            "clipboard_note_open",
            "records_editor_set",
            "records_editor_escape",
            "records_navigation_resolve",
            "clipboard_detail_mode_exit",
            "clipboard_detail_view_cycle",
            "clipboard_detail_derived_set",
            "clipboard_detail_action_trigger",
            "clipboard_feedback_emit",
            "clipboard_detail_mode_forget",
            "clipboard_width_set",
            "clipboard_record_use",
            "clipboard_record_copy",
            "clipboard_query",
            "clipboard_record_detail",
            "clipboard_record_files_page",
            "clipboard_file_text_preview",
            "clipboard_file_text_copy",
            "clipboard_file_text_paste",
            "clipboard_image_qr_codes",
            "clipboard_image_text_extract",
            "clipboard_image_enlarge",
            "clipboard_data_image_enlarge",
            "clipboard_data_image_copy",
            "clipboard_data_image_paste",
            "clipboard_text_copy",
            "clipboard_text_paste",
            "clipboard_open_url",
            "clipboard_open_target",
            "clipboard_record_has_text",
            "clipboard_record_drag",
            "clipboard_record_process",
            "clipboard_translation_take",
            "clipboard_record_update",
            "clipboard_record_reorder",
            "bookmark_group_create",
            "bookmark_group_update",
            "bookmark_group_record_count",
            "bookmark_group_delete",
            "clipboard_link_favicons_prefetch",
            "clipboard_link_preview_get",
            "clipboard_link_preview_cancel",
            "clipboard_capture_set",
            "clipboard_auto_image_ocr_set",
            "clipboard_capture_limits_set",
            "clipboard_recording_type_set",
            "clipboard_options_get",
            "clipboard_excluded_app_pick",
            "clipboard_excluded_app_remove",
            "clipboard_ignored_type_add",
            "clipboard_ignored_type_update",
            "clipboard_ignored_type_remove",
            "clipboard_ignored_types_reset",
            "clipboard_ignored_regex_add",
            "clipboard_ignored_regex_update",
            "clipboard_ignored_regex_remove",
            "clipboard_ignore_secrets_set",
            "clipboard_behavior_set",
            "clipboard_link_preview_set",
            "clipboard_smart_views_set",
            "clipboard_search_set",
            "records_open_focus_set",
            "records_preview_lines_set",
            "records_image_height_set",
            "clipboard_record_shortcut_set",
            "records_storage_info",
            "records_cleanup_preview",
            "records_cleanup_apply",
            "records_storage_cleanup_preview",
            "records_storage_cleanup_apply",
            "storage_location_info",
            "storage_open_data_dir",
            "storage_open_log_dir",
            "storage_data_dir_pick",
            "storage_data_dir_reset",
            "clipboard_shortcut_set",
            "clipboard_image",
            "clipboard_files",
            "locale_set",
            "appearance_set",
            "theme_set",
            "window_position_mode_set",
            "launch_at_login_set",
            "show_in_menu_bar_set",
            "settings_section_reset",
            "settings_open_github",
            "backup_export",
            "backup_import_pick",
            "backup_import_unlock",
            "backup_import_apply",
            "permission_request",
        ]),
    ))
    .expect("failed to build Nami manifest");
}

fn build_apple_translation_bridge() {
    use std::path::PathBuf;
    use std::process::Command;

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let swift_file = manifest_dir.join("swift/AppleTranslationBridge.swift");
    println!("cargo:rerun-if-changed={}", swift_file.display());

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let object_file = out_dir.join("AppleTranslationBridge.o");
    let archive_file = out_dir.join("libnami_apple_translation.a");

    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "aarch64".into());
    let target_triple = match arch.as_str() {
        "aarch64" => "arm64-apple-macos13.0",
        "x86_64" => "x86_64-apple-macos13.0",
        other => panic!("unsupported macOS target arch for Apple Translation bridge: {other}"),
    };

    let sdk_output = Command::new("xcrun")
        .args(["--sdk", "macosx", "--show-sdk-path"])
        .output()
        .expect("failed to query macOS SDK path via xcrun");
    assert!(
        sdk_output.status.success(),
        "xcrun --show-sdk-path failed: {}",
        String::from_utf8_lossy(&sdk_output.stderr)
    );
    let sdk_path = String::from_utf8(sdk_output.stdout)
        .expect("invalid UTF-8 in macOS SDK path")
        .trim()
        .to_string();

    let swiftc_output = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .expect("failed to locate swiftc via xcrun");
    assert!(
        swiftc_output.status.success(),
        "xcrun --find swiftc failed: {}",
        String::from_utf8_lossy(&swiftc_output.stderr)
    );
    let swiftc_path = PathBuf::from(
        String::from_utf8(swiftc_output.stdout)
            .expect("invalid UTF-8 in swiftc path")
            .trim(),
    );

    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".into());
    let opt_flag = if profile == "release" { "-O" } else { "-Onone" };

    let compile_status = Command::new(&swiftc_path)
        .args([
            opt_flag,
            "-c",
            "-parse-as-library",
            "-target",
            target_triple,
            "-sdk",
            &sdk_path,
        ])
        .arg(&swift_file)
        .arg("-o")
        .arg(&object_file)
        .status()
        .expect("failed to invoke swiftc for AppleTranslationBridge.swift");
    assert!(
        compile_status.success(),
        "swiftc failed compiling AppleTranslationBridge.swift"
    );

    let archive_status = Command::new("ar")
        .args(["rcs"])
        .arg(&archive_file)
        .arg(&object_file)
        .status()
        .expect("failed to archive libnami_apple_translation.a");
    assert!(
        archive_status.success(),
        "ar failed creating libnami_apple_translation.a"
    );

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=nami_apple_translation");
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    if let Some(swift_lib_dir) = swiftc_path
        .parent()
        .and_then(|bin| bin.parent())
        .map(|usr| usr.join("lib/swift/macosx"))
    {
        if swift_lib_dir.is_dir() {
            println!("cargo:rustc-link-search=native={}", swift_lib_dir.display());
        }
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rustc-link-arg=-Wl,-weak_framework,Translation");
    println!("cargo:rustc-link-arg=-Wl,-weak_framework,_Translation_SwiftUI");
}

fn generate_builtin_site_hosts() {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::PathBuf;

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let json_path = manifest_dir.join("../src/shared/builtinSiteHosts.json");
    println!("cargo:rerun-if-changed={}", json_path.display());

    let raw = fs::read_to_string(&json_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", json_path.display()));

    let mut exact = BTreeSet::<String>::new();
    let mut suffix = BTreeSet::<String>::new();

    extract_json_string_arrays(&raw, "\"exact\"", &mut exact);
    extract_json_string_arrays(&raw, "\"suffix\"", &mut suffix);

    assert!(
        !exact.is_empty(),
        "builtinSiteHosts.json must declare at least one exact host"
    );

    let mut cleanup = BTreeSet::<String>::new();
    for host in &exact {
        assert!(
            is_valid_ascii_domain(host) && !host.starts_with('.'),
            "invalid exact builtin host in builtinSiteHosts.json: {host}"
        );
        cleanup.insert(host.clone());
    }
    for sfx in &suffix {
        assert!(
            sfx.starts_with('.') && is_valid_ascii_domain(&sfx[1..]),
            "invalid suffix builtin host in builtinSiteHosts.json: {sfx}"
        );
        let base = &sfx[1..];
        cleanup.insert(base.to_string());
        cleanup.insert(format!("www.{base}"));
    }
    for common_sub in [
        "en.wikipedia.org",
        "zh.wikipedia.org",
        "gist.github.com",
        "studio.lucide.dev",
        "w.wallhaven.cc",
        "th.wallhaven.cc",
        "cn.nytimes.com",
        "cn.bing.com",
        "baike.baidu.com",
        "tieba.baidu.com",
        "fanyi.baidu.com",
        "pan.baidu.com",
        "movie.douban.com",
        "book.douban.com",
        "music.douban.com",
        "m.facebook.com",
        "cn.tradingview.com",
        "hk.trip.com",
        "hotels.ctrip.com",
        "forum.freecodecamp.org",
    ] {
        assert!(
            suffix.iter().any(|sfx| common_sub.ends_with(sfx.as_str())),
            "cleanup subdomain must match a declared builtin suffix: {common_sub}"
        );
        cleanup.insert(common_sub.to_string());
    }

    let mut out = String::with_capacity(4096);
    out.push_str("// @generated by src-tauri/build.rs from src/shared/builtinSiteHosts.json\n");
    write_str_slice(&mut out, "BUILTIN_SITE_EXACT_HOSTS", &exact);
    write_str_slice(&mut out, "BUILTIN_SITE_SUFFIX_HOSTS", &suffix);
    write_str_slice(&mut out, "BUILTIN_SITE_CLEANUP_HOSTS", &cleanup);
    out.push_str(
        "pub(crate) fn is_builtin_site_host(canonical_host: &str) -> bool {\n\
         \x20\x20\x20\x20BUILTIN_SITE_EXACT_HOSTS.binary_search(&canonical_host).is_ok()\n\
         \x20\x20\x20\x20\x20\x20\x20\x20|| BUILTIN_SITE_SUFFIX_HOSTS\n\
         \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20.iter()\n\
         \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20.any(|suffix| canonical_host.ends_with(suffix))\n\
         }\n",
    );

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let dest = out_dir.join("builtin_site_hosts.rs");
    fs::write(&dest, out).unwrap_or_else(|err| panic!("failed to write {}: {err}", dest.display()));
}

fn extract_json_string_arrays(
    raw: &str,
    key_token: &str,
    out: &mut std::collections::BTreeSet<String>,
) {
    let mut cursor = 0usize;
    while let Some(found) = raw[cursor..].find(key_token) {
        let after_key = cursor + found + key_token.len();
        let Some(open_rel) = raw[after_key..].find('[') else {
            panic!("missing '[' after {key_token} in builtinSiteHosts.json");
        };
        let array_start = after_key + open_rel + 1;
        let Some(close_rel) = raw[array_start..].find(']') else {
            panic!("missing ']' for {key_token} array in builtinSiteHosts.json");
        };
        let body = &raw[array_start..array_start + close_rel];
        let mut idx = 0usize;
        let bytes = body.as_bytes();
        while idx < bytes.len() {
            if bytes[idx] == b'"' {
                let start = idx + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'"' {
                    assert!(
                        bytes[end] != b'\\',
                        "unexpected escape in builtinSiteHosts.json"
                    );
                    end += 1;
                }
                assert!(
                    end < bytes.len(),
                    "unterminated string in builtinSiteHosts.json"
                );
                out.insert(body[start..end].to_string());
                idx = end + 1;
            } else {
                idx += 1;
            }
        }
        cursor = array_start + close_rel + 1;
    }
}

fn is_valid_ascii_domain(value: &str) -> bool {
    !value.is_empty()
        && value.contains('.')
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

fn write_str_slice(out: &mut String, name: &str, values: &std::collections::BTreeSet<String>) {
    use std::fmt::Write as _;
    let _ = writeln!(out, "const {name}: &[&str] = &[");
    for value in values {
        let _ = writeln!(out, "    {value:?},");
    }
    out.push_str("];\n");
}

fn generate_builtin_themes() {
    use serde_json::Value;
    use std::collections::BTreeSet;
    use std::fmt::Write as _;
    use std::fs;
    use std::path::PathBuf;

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let themes_dir = manifest_dir.join("../src/themes");
    println!("cargo:rerun-if-changed={}", themes_dir.display());

    let mut json_paths: Vec<PathBuf> = fs::read_dir(&themes_dir)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", themes_dir.display()))
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension().and_then(|ext| ext.to_str()) == Some("json")).then_some(path)
        })
        .collect();
    json_paths.sort();
    assert!(
        !json_paths.is_empty(),
        "src/themes must contain at least one theme JSON file"
    );

    const DEFAULT_THEME_ID: &str = "lunar";

    struct ParsedTheme {
        id: String,
        order: i64,
        light: ResolvedSurface,
        dark: ResolvedSurface,
    }

    struct ResolvedSurface {
        gradient_top: [u8; 3],
        gradient_bottom: [u8; 3],
        ink: [u8; 3],
        surface: [u8; 3],
        checkerboard_a: [u8; 4],
        checkerboard_b: [u8; 4],
    }

    fn parse_hex_rgb(value: &str, label: &str) -> [u8; 3] {
        let bytes = value.as_bytes();
        assert!(
            bytes.len() == 7 && bytes[0] == b'#',
            "invalid hex color for {label}: {value}"
        );
        std::array::from_fn(|i| {
            let start = 1 + i * 2;
            u8::from_str_radix(&value[start..start + 2], 16)
                .unwrap_or_else(|_| panic!("invalid hex color for {label}: {value}"))
        })
    }

    fn mix_rgb(a: [u8; 3], b: [u8; 3], weight_b: f64) -> [u8; 3] {
        let t = weight_b.clamp(0.0, 1.0);
        let s = 1.0 - t;
        std::array::from_fn(|i| {
            (f64::from(a[i]) * s + f64::from(b[i]) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        })
    }

    fn opt_hex(
        map: Option<&serde_json::Map<String, Value>>,
        key: &str,
        label: &str,
    ) -> Option<[u8; 3]> {
        map?.get(key).map(|v| {
            let raw = v
                .as_str()
                .unwrap_or_else(|| panic!("{label}.{key} must be a hex string"));
            parse_hex_rgb(raw, &format!("{label}.{key}"))
        })
    }

    fn resolve_surface(mode: &Value, dark: bool, label: &str) -> ResolvedSurface {
        let obj = mode
            .as_object()
            .unwrap_or_else(|| panic!("{label} must be a JSON object"));
        let req = |key: &str| -> [u8; 3] {
            opt_hex(Some(obj), key, label).unwrap_or_else(|| panic!("missing string {label}.{key}"))
        };

        let bg = req("background");
        let bg2 = opt_hex(Some(obj), "backgroundSecondary", label).unwrap_or(bg);
        let fg = req("foreground");
        let _ = req("selection");
        let _ = req("loader");

        let card = opt_hex(Some(obj), "card", label).unwrap_or_else(|| {
            if dark {
                mix_rgb(bg2, fg, 0.08)
            } else {
                mix_rgb(bg, bg2, 0.25)
            }
        });

        let settings_label = format!("{label}.settings");
        let settings_obj = obj.get("settings").and_then(Value::as_object);
        let settings_sidebar =
            opt_hex(settings_obj, "sidebar", &settings_label).unwrap_or_else(|| {
                if dark {
                    mix_rgb(bg2, card, 0.4)
                } else {
                    mix_rgb(bg, bg2, 0.42)
                }
            });
        let settings_page_top =
            opt_hex(settings_obj, "pageTop", &settings_label).unwrap_or_else(|| {
                if dark {
                    mix_rgb(bg, card, 0.48)
                } else {
                    bg
                }
            });
        let settings_card = opt_hex(settings_obj, "card", &settings_label).unwrap_or_else(|| {
            if dark {
                card
            } else {
                mix_rgb(bg, [255, 255, 255], 0.65)
            }
        });

        let (cb_a, cb_b) = if let Some(pair) = obj.get("checkerboard") {
            let arr = pair
                .as_array()
                .unwrap_or_else(|| panic!("{label}.checkerboard must be a 2-element array"));
            assert!(
                arr.len() == 2,
                "{label}.checkerboard must have exactly 2 colors"
            );
            let pair_hex = |idx: usize| {
                let raw = arr[idx]
                    .as_str()
                    .unwrap_or_else(|| panic!("{label}.checkerboard[{idx}] must be a hex string"));
                parse_hex_rgb(raw, &format!("{label}.checkerboard[{idx}]"))
            };
            (pair_hex(0), pair_hex(1))
        } else if dark {
            (settings_page_top, mix_rgb(card, fg, 0.08))
        } else {
            (settings_card, mix_rgb(settings_sidebar, fg, 0.06))
        };

        ResolvedSurface {
            gradient_top: bg,
            gradient_bottom: bg2,
            ink: fg,
            surface: card,
            checkerboard_a: [cb_a[0], cb_a[1], cb_a[2], 0xff],
            checkerboard_b: [cb_b[0], cb_b[1], cb_b[2], 0xff],
        }
    }

    fn is_valid_theme_id(id: &str) -> bool {
        let bytes = id.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= 32
            && bytes[0].is_ascii_lowercase()
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    }

    fn fmt_channel(value: u8) -> String {
        match value {
            0 => "0.0".to_owned(),
            255 => "1.0".to_owned(),
            other => format!("{other}.0 / 255.0"),
        }
    }

    fn fmt_rgb(rgb: [u8; 3]) -> String {
        format!(
            "[{}, {}, {}]",
            fmt_channel(rgb[0]),
            fmt_channel(rgb[1]),
            fmt_channel(rgb[2])
        )
    }

    let mut parsed = Vec::with_capacity(json_paths.len());
    let mut seen_ids = BTreeSet::new();
    for path in &json_paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let raw = fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        let doc: Value = serde_json::from_str(&raw)
            .unwrap_or_else(|err| panic!("invalid JSON in {}: {err}", path.display()));
        assert_eq!(
            doc.get("schemaVersion").and_then(Value::as_i64),
            Some(1),
            "unsupported schemaVersion in {}",
            path.display()
        );
        let id = doc
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("missing id in {}", path.display()))
            .to_owned();
        assert!(
            is_valid_theme_id(&id),
            "invalid theme id {id:?} in {}",
            path.display()
        );
        assert!(
            seen_ids.insert(id.clone()),
            "duplicate theme id {id:?} in {}",
            path.display()
        );
        let order = doc.get("order").and_then(Value::as_i64).unwrap_or(100);
        let swatch = doc
            .get("swatch")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("missing swatch array in {}", path.display()));
        assert_eq!(
            swatch.len(),
            2,
            "swatch must have 2 colors in {}",
            path.display()
        );
        for (idx, item) in swatch.iter().enumerate() {
            let hex = item.as_str().unwrap_or_else(|| {
                panic!("swatch[{idx}] must be a hex string in {}", path.display())
            });
            let _ = parse_hex_rgb(hex, &format!("{id}.swatch[{idx}]"));
        }
        let light = resolve_surface(
            doc.get("light")
                .unwrap_or_else(|| panic!("missing light section in {}", path.display())),
            false,
            &format!("{id}.light"),
        );
        let dark = resolve_surface(
            doc.get("dark")
                .unwrap_or_else(|| panic!("missing dark section in {}", path.display())),
            true,
            &format!("{id}.dark"),
        );
        parsed.push(ParsedTheme {
            id,
            order,
            light,
            dark,
        });
    }

    parsed.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    let default_index = parsed
        .iter()
        .position(|theme| theme.id == DEFAULT_THEME_ID)
        .unwrap_or_else(|| panic!("src/themes must define default theme {DEFAULT_THEME_ID:?}"));
    assert!(parsed.len() <= u16::MAX as usize, "too many builtin themes");

    let mut out = String::with_capacity(4096);
    out.push_str("// @generated by src-tauri/build.rs from src/themes/*.json\n");
    let _ = writeln!(
        out,
        "pub const DEFAULT_THEME_ID: &str = {DEFAULT_THEME_ID:?};"
    );
    let _ = writeln!(out, "const DEFAULT_THEME_INDEX: u16 = {default_index};");
    out.push_str("pub const BUILTIN_THEMES: &[BuiltinTheme] = &[\n");
    for theme in &parsed {
        let _ = writeln!(out, "    BuiltinTheme {{");
        let _ = writeln!(out, "        id: {:?},", theme.id);
        for (field, surface) in [("light", &theme.light), ("dark", &theme.dark)] {
            let _ = writeln!(out, "        {field}: ThemeSurfacePalette {{");
            let _ = writeln!(
                out,
                "            gradient_top: {},",
                fmt_rgb(surface.gradient_top)
            );
            let _ = writeln!(
                out,
                "            gradient_bottom: {},",
                fmt_rgb(surface.gradient_bottom)
            );
            let _ = writeln!(out, "            ink: {},", fmt_rgb(surface.ink));
            let _ = writeln!(out, "            surface: {},", fmt_rgb(surface.surface));
            let _ = writeln!(
                out,
                "            checkerboard_a: {:?},",
                surface.checkerboard_a
            );
            let _ = writeln!(
                out,
                "            checkerboard_b: {:?},",
                surface.checkerboard_b
            );
            let _ = writeln!(out, "        }},");
        }
        let _ = writeln!(out, "    }},");
    }
    out.push_str("];\n");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let dest = out_dir.join("builtin_themes.rs");
    fs::write(&dest, out).unwrap_or_else(|err| panic!("failed to write {}: {err}", dest.display()));
}
