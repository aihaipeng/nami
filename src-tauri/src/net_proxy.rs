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

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProxyCandidate {
    Valid(String),
    CredentialsUnsupported,
    Invalid,
}

#[cfg(any(target_os = "macos", test))]
fn format_static_proxy_candidate(scheme: &str, host: &str, port: i64) -> ProxyCandidate {
    let trimmed = host.trim();
    if trimmed.contains('@') {
        return ProxyCandidate::CredentialsUnsupported;
    }
    if trimmed.is_empty()
        || !(1..=65535).contains(&port)
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return ProxyCandidate::Invalid;
    }
    let formatted_host = bracket_ipv6_host(trimmed);
    let candidate = format!("{scheme}://{formatted_host}:{port}");
    match crate::translation::configured_proxy(&candidate, true) {
        Ok(Some(_)) => ProxyCandidate::Valid(candidate),
        _ => ProxyCandidate::Invalid,
    }
}

#[cfg(test)]
fn format_static_proxy(scheme: &str, host: &str, port: i64) -> Option<String> {
    match format_static_proxy_candidate(scheme, host, port) {
        ProxyCandidate::Valid(url) => Some(url),
        ProxyCandidate::CredentialsUnsupported | ProxyCandidate::Invalid => None,
    }
}

fn normalize_env_proxy_candidate(raw: &str) -> ProxyCandidate {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 2_048 {
        return ProxyCandidate::Invalid;
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    if crate::translation::proxy_contains_credentials(&candidate) {
        return ProxyCandidate::CredentialsUnsupported;
    }
    let Ok(parsed) = reqwest::Url::parse(&candidate) else {
        return ProxyCandidate::Invalid;
    };
    let scheme = match parsed.scheme() {
        "http" => "http",
        "https" => "https",
        "socks5" | "socks5h" => "socks5",
        _ => return ProxyCandidate::Invalid,
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return ProxyCandidate::CredentialsUnsupported;
    }
    if parsed.query().is_some()
        || parsed.fragment().is_some()
        || (parsed.path() != "" && parsed.path() != "/")
    {
        return ProxyCandidate::Invalid;
    }
    let Some(host) = parsed.host_str() else {
        return ProxyCandidate::Invalid;
    };
    let formatted_host = bracket_ipv6_host(host);
    let normalized = match parsed.port() {
        Some(port) => format!("{scheme}://{formatted_host}:{port}"),
        None => format!("{scheme}://{formatted_host}"),
    };
    match crate::translation::configured_proxy(&normalized, true) {
        Ok(Some(_)) => ProxyCandidate::Valid(normalized),
        _ => ProxyCandidate::Invalid,
    }
}

#[cfg(test)]
fn normalize_env_proxy(raw: &str) -> Option<String> {
    match normalize_env_proxy_candidate(raw) {
        ProxyCandidate::Valid(url) => Some(url),
        ProxyCandidate::CredentialsUnsupported | ProxyCandidate::Invalid => None,
    }
}

fn first_valid_candidate<I>(candidates: I) -> ProxyCandidate
where
    I: IntoIterator<Item = ProxyCandidate>,
{
    let mut saw_credentials = false;
    for candidate in candidates {
        match candidate {
            ProxyCandidate::Valid(url) => return ProxyCandidate::Valid(url),
            ProxyCandidate::CredentialsUnsupported => saw_credentials = true,
            ProxyCandidate::Invalid => {}
        }
    }
    if saw_credentials {
        ProxyCandidate::CredentialsUnsupported
    } else {
        ProxyCandidate::Invalid
    }
}

#[cfg(target_os = "macos")]
fn detect_macos_static_proxy_candidate() -> ProxyCandidate {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
    use std::{ffi::c_void, ptr::NonNull};

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCopyProxies(store: *const c_void) -> *const CFDictionary;
    }

    let Some(ptr) = NonNull::new(unsafe { SCDynamicStoreCopyProxies(std::ptr::null()) }.cast_mut())
    else {
        return ProxyCandidate::Invalid;
    };
    let dict: CFRetained<CFDictionary> = unsafe { CFRetained::from_raw(ptr) };
    let dict: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(dict) };

    // On macOS, "Secure Web Proxy (HTTPS)" is a plain HTTP CONNECT proxy for HTTPS traffic,
    // so both HTTPS and HTTP system proxy entries map to the `http` scheme.
    let entries = [
        (
            "HTTPSEnable",
            "HTTPSProxy",
            "HTTPSPort",
            "HTTPSUser",
            "http",
        ),
        ("HTTPEnable", "HTTPProxy", "HTTPPort", "HTTPUser", "http"),
        (
            "SOCKSEnable",
            "SOCKSProxy",
            "SOCKSPort",
            "SOCKSUser",
            "socks5",
        ),
    ];

    let cf_i64 = |key: &str| {
        dict.get(&CFString::from_str(key))
            .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
    };
    let cf_str = |key: &str| {
        dict.get(&CFString::from_str(key))
            .and_then(|v| v.downcast_ref::<CFString>().map(ToString::to_string))
    };

    first_valid_candidate(entries.into_iter().filter_map(
        |(enable_key, host_key, port_key, user_key, scheme)| {
            if cf_i64(enable_key) != Some(1) {
                return None;
            }
            let host = cf_str(host_key)?;
            let port = cf_i64(port_key)?;
            if cf_str(user_key).is_some_and(|user| !user.trim().is_empty()) {
                return Some(ProxyCandidate::CredentialsUnsupported);
            }
            Some(format_static_proxy_candidate(scheme, &host, port))
        },
    ))
}

fn detect_env_proxy_from<I, S>(values: I) -> ProxyCandidate
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    first_valid_candidate(
        values
            .into_iter()
            .map(|raw| normalize_env_proxy_candidate(raw.as_ref())),
    )
}

fn detect_env_proxy_candidate() -> ProxyCandidate {
    detect_env_proxy_from(
        PROXY_ENV_KEYS
            .into_iter()
            .filter_map(|key| std::env::var_os(key).and_then(|val| val.into_string().ok())),
    )
}

/// Detects the active OS static proxy (or process proxy environment variable as fallback)
/// for one-shot import in Settings. PAC scripts are ignored, and credentialed URLs report
/// `Err("proxy_credentials_unsupported")` when no non-credentialed proxy is available.
pub fn detect_system_proxy_status() -> Result<Option<String>, &'static str> {
    #[cfg(target_os = "macos")]
    let candidates = [
        detect_macos_static_proxy_candidate(),
        detect_env_proxy_candidate(),
    ];
    #[cfg(not(target_os = "macos"))]
    let candidates = [detect_env_proxy_candidate()];

    match first_valid_candidate(candidates) {
        ProxyCandidate::Valid(url) => Ok(Some(url)),
        ProxyCandidate::CredentialsUnsupported => Err("proxy_credentials_unsupported"),
        ProxyCandidate::Invalid => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        detect_env_proxy_from, format_static_proxy, format_static_proxy_candidate,
        normalize_env_proxy, normalize_env_proxy_candidate, ProxyCandidate,
    };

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
        assert_eq!(
            format_static_proxy_candidate("http", "user:pass@127.0.0.1", 7890),
            ProxyCandidate::CredentialsUnsupported
        );
        assert_eq!(
            normalize_env_proxy_candidate("http://user:pass@127.0.0.1:7890"),
            ProxyCandidate::CredentialsUnsupported
        );
        assert_eq!(
            detect_env_proxy_from(["http://user:pass@127.0.0.1:7890"]),
            ProxyCandidate::CredentialsUnsupported
        );
        assert_eq!(
            detect_env_proxy_from(["http://user:pass@127.0.0.1:7890", "socks5://127.0.0.1:1080"]),
            ProxyCandidate::Valid("socks5://127.0.0.1:1080".into())
        );
    }
}
