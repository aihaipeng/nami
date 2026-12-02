fn main() {
    generate_builtin_site_hosts();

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
            "translation_engine_set",
            "translation_language_settings_open",
            "translation_preferences_set",
            "translation_shortcut_set",
            "translation_shortcuts_restore",
            "translation_shortcut_capture",
            "selection_take",
            "selection_present",
            "window_show",
            "window_hide",
            "window_pin",
            "records_details_toggle",
            "clipboard_details_select",
            "clipboard_key_forward",
            "clipboard_note_open",
            "records_editor_set",
            "records_editor_escape",
            "records_navigation_resolve",
            "clipboard_detail_qr_set",
            "clipboard_detail_mode_exit",
            "clipboard_detail_preview_set",
            "clipboard_detail_mode_forget",
            "clipboard_width_set",
            "clipboard_record_use",
            "clipboard_query",
            "clipboard_record_detail",
            "clipboard_file_text_preview",
            "clipboard_image_qr_codes",
            "clipboard_qr_image_copy",
            "clipboard_qr_image_save",
            "clipboard_qr_enlarge",
            "clipboard_image_enlarge",
            "clipboard_data_image_enlarge",
            "clipboard_text_copy",
            "clipboard_text_paste",
            "clipboard_open_url",
            "clipboard_open_target",
            "clipboard_record_has_text",
            "clipboard_record_drag",
            "clipboard_record_process",
            "clipboard_translation_take",
            "clipboard_record_update",
            "clipboard_link_favicons_prefetch",
            "clipboard_link_preview_get",
            "clipboard_link_preview_cancel",
            "clipboard_capture_set",
            "clipboard_recording_type_set",
            "clipboard_options_get",
            "clipboard_excluded_app_pick",
            "clipboard_excluded_app_remove",
            "clipboard_ignored_type_add",
            "clipboard_ignored_type_update",
            "clipboard_ignored_type_remove",
            "clipboard_ignored_regex_add",
            "clipboard_ignored_regex_remove",
            "clipboard_ignore_secrets_set",
            "clipboard_behavior_set",
            "clipboard_link_preview_set",
            "clipboard_search_set",
            "records_open_focus_set",
            "records_preview_lines_set",
            "clipboard_record_shortcut_set",
            "records_storage_info",
            "records_cleanup_preview",
            "records_cleanup_apply",
            "clipboard_shortcut_set",
            "clipboard_image",
            "clipboard_files",
            "locale_set",
            "window_position_mode_set",
            "launch_at_login_set",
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
