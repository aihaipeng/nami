const PROXY_ENV_KEYS: [&str; 6] = [
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
];

fn bracket_ipv6_host(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

fn format_static_proxy(scheme: &str, host: &str, port: i64) -> Option<String> {
    let trimmed = host.trim();
    if trimmed.is_empty()
        || !(1..=65535).contains(&port)
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.contains('@')
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return None;
    }
    let formatted_host = bracket_ipv6_host(trimmed);
    let candidate = format!("{scheme}://{formatted_host}:{port}");
    crate::translation::configured_proxy(&candidate, true)
        .ok()
        .flatten()
        .map(|_| candidate)
}

fn normalize_env_proxy(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 2_048 {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    if crate::translation::proxy_contains_credentials(&candidate) {
        return None;
    }
    let parsed = reqwest::Url::parse(&candidate).ok()?;
    let scheme = match parsed.scheme() {
        "http" => "http",
        "https" => "https",
        "socks5" | "socks5h" => "socks5",
        _ => return None,
    };
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || (parsed.path() != "" && parsed.path() != "/")
    {
        return None;
    }
    let formatted_host = bracket_ipv6_host(parsed.host_str()?);
    let normalized = match parsed.port() {
        Some(port) => format!("{scheme}://{formatted_host}:{port}"),
        None => format!("{scheme}://{formatted_host}"),
    };
    crate::translation::configured_proxy(&normalized, true)
        .ok()
        .flatten()
        .map(|_| normalized)
}

#[cfg(target_os = "macos")]
fn detect_macos_static_proxy() -> Option<String> {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
    use std::{ffi::c_void, ptr::NonNull};

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCopyProxies(store: *const c_void) -> *const CFDictionary;
    }

    let ptr = NonNull::new(unsafe { SCDynamicStoreCopyProxies(std::ptr::null()) }.cast_mut())?;
    let dict: CFRetained<CFDictionary> = unsafe { CFRetained::from_raw(ptr) };
    let dict: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(dict) };

    // On macOS, "Secure Web Proxy (HTTPS)" is a plain HTTP CONNECT proxy for HTTPS traffic,
    // so both HTTPS and HTTP system proxy entries map to the `http` scheme.
    let entries = [
        ("HTTPSEnable", "HTTPSProxy", "HTTPSPort", "http"),
        ("HTTPEnable", "HTTPProxy", "HTTPPort", "http"),
        ("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "socks5"),
    ];

    let cf_i64 = |key: &str| {
        dict.get(&CFString::from_str(key))
            .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
    };

    for (enable_key, host_key, port_key, scheme) in entries {
        if cf_i64(enable_key) != Some(1) {
            continue;
        }
        let Some(host) = dict
            .get(&CFString::from_str(host_key))
            .and_then(|v| v.downcast_ref::<CFString>().map(ToString::to_string))
        else {
            continue;
        };
        let Some(port) = cf_i64(port_key) else {
            continue;
        };
        if let Some(url) = format_static_proxy(scheme, &host, port) {
            return Some(url);
        }
    }
    None
}

fn detect_env_proxy() -> Option<String> {
    PROXY_ENV_KEYS
        .into_iter()
        .find_map(|key| std::env::var_os(key).and_then(|val| normalize_env_proxy(val.to_str()?)))
}

/// Detects the active OS static proxy (or process proxy environment variable as fallback)
/// for one-shot import in Settings. PAC scripts and credentialed URLs are ignored.
pub fn detect_system_proxy() -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Some(url) = detect_macos_static_proxy() {
        return Some(url);
    }

    detect_env_proxy()
}

#[cfg(test)]
mod tests {
    use super::{format_static_proxy, normalize_env_proxy};

    #[test]
    fn format_static_proxy_formats_valid_hosts_and_rejects_invalid_entries() {
        assert_eq!(
            format_static_proxy("http", "127.0.0.1", 7890).as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            format_static_proxy("socks5", "::1", 1080).as_deref(),
            Some("socks5://[::1]:1080")
        );
        assert_eq!(
            format_static_proxy("http", "proxy.internal.local", 8080).as_deref(),
            Some("http://proxy.internal.local:8080")
        );
        assert_eq!(format_static_proxy("http", "", 7890), None);
        assert_eq!(format_static_proxy("http", "127.0.0.1", 0), None);
        assert_eq!(format_static_proxy("http", "127.0.0.1", 70000), None);
        assert_eq!(
            format_static_proxy("http", "user:pass@127.0.0.1", 7890),
            None
        );
        assert_eq!(format_static_proxy("http", "127.0.0.1/path", 7890), None);
    }

    #[test]
    fn normalize_env_proxy_supports_standard_schemes_and_rejects_credentials() {
        assert_eq!(
            normalize_env_proxy("http://127.0.0.1:7890/").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            normalize_env_proxy("https://proxy.example.com:8443").as_deref(),
            Some("https://proxy.example.com:8443")
        );
        assert_eq!(
            normalize_env_proxy("socks5h://127.0.0.1:1080").as_deref(),
            Some("socks5://127.0.0.1:1080")
        );
        assert_eq!(
            normalize_env_proxy("127.0.0.1:7890").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(normalize_env_proxy(""), None);
        assert_eq!(normalize_env_proxy("http://user:pass@127.0.0.1:7890"), None);
        assert_eq!(normalize_env_proxy("ftp://127.0.0.1:21"), None);
        assert_eq!(normalize_env_proxy("http://127.0.0.1:7890/sub"), None);
    }
}
