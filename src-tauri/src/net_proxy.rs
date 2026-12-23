use reqwest::Url;
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const SYSTEM_PROXY_CACHE_TTL: Duration = Duration::from_secs(3);

struct CachedSystemProxy {
    config: SystemProxyConfig,
    fetched_at: Instant,
}

static SYSTEM_PROXY_CACHE: OnceLock<Mutex<Option<CachedSystemProxy>>> = OnceLock::new();

fn system_proxy_cache() -> &'static Mutex<Option<CachedSystemProxy>> {
    SYSTEM_PROXY_CACHE.get_or_init(|| Mutex::new(None))
}

/// Clears the cached system proxy configuration so the next lookup re-reads live OS settings.
pub fn invalidate_system_proxy_cache() {
    *crate::lock_or_recover(system_proxy_cache()) = None;
}

const HTTPS_PROXY_ENV_KEYS: [&str; 2] = ["HTTPS_PROXY", "https_proxy"];
const HTTP_PROXY_ENV_KEYS: [&str; 2] = ["HTTP_PROXY", "http_proxy"];
const ALL_PROXY_ENV_KEYS: [&str; 2] = ["ALL_PROXY", "all_proxy"];
const NO_PROXY_ENV_KEYS: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// Snapshot of the active OS system proxy (or process environment proxy fallback).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemProxyConfig {
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub no_proxy: Vec<String>,
    pub exclude_simple_hostnames: bool,
}

impl SystemProxyConfig {
    pub fn has_proxy(&self) -> bool {
        self.http_proxy.is_some() || self.https_proxy.is_some() || self.socks_proxy.is_some()
    }

    #[cfg(test)]
    pub fn from_single_url(raw: &str) -> Result<Self, String> {
        let normalized = normalize_proxy_url(raw, false)
            .ok_or_else(|| "Enter a valid HTTP, HTTPS, or SOCKS5 proxy URL.".to_string())?;
        Ok(Self {
            http_proxy: Some(normalized.clone()),
            https_proxy: Some(normalized),
            ..Self::default()
        })
    }

    pub fn is_bypassed(&self, url: &Url) -> bool {
        let Some(raw_host) = url.host_str() else {
            return false;
        };
        let host = normalize_host(raw_host);
        let is_simple_hostname = !host.contains(':') && !host.contains('.');
        if self.exclude_simple_hostnames && is_simple_hostname {
            return true;
        }
        let target_ip = host.parse::<IpAddr>().ok();
        let target_port = url.port_or_known_default();
        self.no_proxy.iter().any(|rule| {
            matches_bypass_rule(rule, &host, is_simple_hostname, target_ip, target_port)
        })
    }

    pub fn proxy_for_url(&self, url: &Url) -> Option<String> {
        if !self.has_proxy() || self.is_bypassed(url) {
            return None;
        }
        match url.scheme() {
            "https" => self
                .https_proxy
                .clone()
                .or_else(|| self.socks_proxy.clone()),
            "http" => self.http_proxy.clone().or_else(|| self.socks_proxy.clone()),
            _ => None,
        }
    }

    pub fn to_reqwest_proxy(&self) -> Option<reqwest::Proxy> {
        if !self.has_proxy() {
            return None;
        }
        let config = self.clone();
        Some(reqwest::Proxy::custom(move |url| config.proxy_for_url(url)))
    }
}

fn matches_domain_suffix(host: &str, domain: &str) -> bool {
    !domain.is_empty()
        && (host == domain || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.')))
}

fn matches_bypass_rule(
    raw_rule: &str,
    host: &str,
    is_simple_hostname: bool,
    target_ip: Option<IpAddr>,
    target_port: Option<u16>,
) -> bool {
    let rule = raw_rule.trim().to_ascii_lowercase();
    if rule.is_empty() {
        return false;
    }
    if rule == "*" {
        return true;
    }
    if rule == "<local>" {
        return is_simple_hostname;
    }
    if rule.contains('/') {
        return matches_cidr(&rule, target_ip);
    }

    let (host_pattern, rule_port) = split_rule_host_port(&rule);
    if rule_port.is_some_and(|expected| target_port != Some(expected)) {
        return false;
    }
    let pattern = normalize_host(host_pattern);
    if pattern.is_empty() {
        return false;
    }

    if let (Some(target_ip), Ok(rule_ip)) = (target_ip, pattern.parse::<IpAddr>()) {
        return target_ip == rule_ip;
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        return matches_domain_suffix(host, suffix);
    }
    if pattern.contains('*') {
        return wildcard_match(&pattern, host);
    }
    let domain = pattern.strip_prefix('.').unwrap_or(&pattern);
    matches_domain_suffix(host, domain)
}

fn normalize_host(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
        trimmed[1..trimmed.len() - 1].to_owned()
    } else {
        trimmed
    }
}

fn bracket_ipv6_host(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

fn split_rule_host_port(rule: &str) -> (&str, Option<u16>) {
    if let Some(rest) = rule.strip_prefix('[') {
        if let Some((ip, after)) = rest.split_once(']') {
            if let Some(port_str) = after.strip_prefix(':') {
                if let Ok(port) = port_str.parse::<u16>() {
                    return (ip, Some(port));
                }
            }
            return (ip, None);
        }
    }
    if rule.matches(':').count() == 1 {
        if let Some((host, port_str)) = rule.split_once(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                return (host, Some(port));
            }
        }
    }
    (rule, None)
}

fn matches_cidr(rule: &str, target: Option<IpAddr>) -> bool {
    let Some(target) = target else {
        return false;
    };
    let Some((addr_str, prefix_str)) = rule.split_once('/') else {
        return false;
    };
    let Ok(network) = addr_str.trim().parse::<IpAddr>() else {
        return false;
    };
    let Ok(prefix) = prefix_str.trim().parse::<u8>() else {
        return false;
    };
    match (target, network) {
        (IpAddr::V4(t), IpAddr::V4(n)) if prefix <= 32 => {
            if prefix == 0 {
                true
            } else {
                let mask = u32::MAX << (32 - prefix);
                (u32::from(t) & mask) == (u32::from(n) & mask)
            }
        }
        (IpAddr::V6(t), IpAddr::V6(n)) if prefix <= 128 => {
            if prefix == 0 {
                true
            } else {
                let mask = u128::MAX << (128 - prefix);
                (u128::from(t) & mask) == (u128::from(n) & mask)
            }
        }
        _ => false,
    }
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut remainder = text;
    if let Some(first) = parts.first() {
        if !first.is_empty() {
            if let Some(rest) = remainder.strip_prefix(first) {
                remainder = rest;
            } else {
                return false;
            }
        }
    }
    for (idx, part) in parts.iter().enumerate().skip(1) {
        let is_last = idx + 1 == parts.len();
        if part.is_empty() {
            continue;
        }
        if is_last {
            return remainder.ends_with(part);
        }
        let Some(pos) = remainder.find(part) else {
            return false;
        };
        remainder = &remainder[pos + part.len()..];
    }
    true
}

#[cfg(any(target_os = "macos", test))]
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
    normalize_proxy_url(&format!("{scheme}://{formatted_host}:{port}"), false)
}

fn normalize_proxy_url(raw: &str, allow_credentials: bool) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 2_048 {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = Url::parse(&candidate).ok()?;
    let scheme = match parsed.scheme() {
        "http" => "http",
        "https" => "https",
        "socks5" => "socks5",
        "socks5h" => "socks5h",
        _ => return None,
    };
    let has_credentials = !parsed.username().is_empty() || parsed.password().is_some();
    if has_credentials && !allow_credentials {
        return None;
    }
    if parsed.query().is_some() || parsed.fragment().is_some() || !matches!(parsed.path(), "" | "/")
    {
        return None;
    }
    let host = parsed.host_str()?;
    let formatted_host = bracket_ipv6_host(host);
    let authority = if has_credentials {
        let user = parsed.username();
        match parsed.password() {
            Some(pass) => format!("{user}:{pass}@{formatted_host}"),
            None => format!("{user}@{formatted_host}"),
        }
    } else {
        formatted_host
    };
    let normalized = match parsed.port() {
        Some(port) => format!("{scheme}://{authority}:{port}"),
        None => format!("{scheme}://{authority}"),
    };
    reqwest::Proxy::all(&normalized).ok()?;
    Some(normalized)
}

#[cfg(any(target_os = "windows", test))]
fn normalize_socks_proxy_url(raw: &str, allow_credentials: bool) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        if let Some(rest) = trimmed.strip_prefix("socks://") {
            format!("socks5h://{rest}")
        } else {
            trimmed.to_owned()
        }
    } else {
        format!("socks5h://{trimmed}")
    };
    normalize_proxy_url(&candidate, allow_credentials)
}

fn first_env_value(keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| std::env::var_os(key).and_then(|val| val.into_string().ok()))
}

fn detect_env_proxy_from(
    https_raw: Option<&str>,
    http_raw: Option<&str>,
    all_raw: Option<&str>,
    no_proxy_raw: Option<&str>,
) -> SystemProxyConfig {
    let mut config = SystemProxyConfig {
        https_proxy: https_raw.and_then(|raw| normalize_proxy_url(raw, true)),
        http_proxy: http_raw.and_then(|raw| normalize_proxy_url(raw, true)),
        ..SystemProxyConfig::default()
    };

    if let Some(all_url) = all_raw.and_then(|raw| normalize_proxy_url(raw, true)) {
        if all_url.starts_with("socks5://") || all_url.starts_with("socks5h://") {
            if config.socks_proxy.is_none() {
                config.socks_proxy = Some(all_url);
            }
        } else {
            if config.http_proxy.is_none() {
                config.http_proxy = Some(all_url.clone());
            }
            if config.https_proxy.is_none() {
                config.https_proxy = Some(all_url);
            }
        }
    }

    if let Some(no_proxy) = no_proxy_raw {
        config.no_proxy = no_proxy
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect();
    }

    config
}

fn detect_env_proxy() -> SystemProxyConfig {
    let https_raw = first_env_value(&HTTPS_PROXY_ENV_KEYS);
    let http_raw = first_env_value(&HTTP_PROXY_ENV_KEYS);
    let all_raw = first_env_value(&ALL_PROXY_ENV_KEYS);
    let no_proxy_raw = first_env_value(&NO_PROXY_ENV_KEYS);
    detect_env_proxy_from(
        https_raw.as_deref(),
        http_raw.as_deref(),
        all_raw.as_deref(),
        no_proxy_raw.as_deref(),
    )
}

#[cfg(target_os = "macos")]
fn detect_macos_system_proxy() -> SystemProxyConfig {
    use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
    use std::{ffi::c_void, ptr::NonNull};

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCopyProxies(store: *const c_void) -> *const CFDictionary;
    }

    let Some(ptr) = NonNull::new(unsafe { SCDynamicStoreCopyProxies(std::ptr::null()) }.cast_mut())
    else {
        return SystemProxyConfig::default();
    };
    let dict: CFRetained<CFDictionary> = unsafe { CFRetained::from_raw(ptr) };
    let dict: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(dict) };

    let cf_i64 = |key: &str| {
        dict.get(&CFString::from_str(key))
            .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
    };
    let cf_str = |key: &str| {
        dict.get(&CFString::from_str(key))
            .and_then(|v| v.downcast_ref::<CFString>().map(ToString::to_string))
    };

    let read_entry =
        |enable_key: &str, host_key: &str, port_key: &str, user_key: &str, scheme: &str| {
            if cf_i64(enable_key) != Some(1) {
                return None;
            }
            if cf_str(user_key).is_some_and(|user| !user.trim().is_empty()) {
                return None;
            }
            let host = cf_str(host_key)?;
            let port = cf_i64(port_key)?;
            format_static_proxy(scheme, &host, port)
        };

    // On macOS, "Secure Web Proxy (HTTPS)" is a plain HTTP CONNECT proxy for HTTPS traffic,
    // so both HTTPS and HTTP entries map to the `http` scheme. SOCKS5 uses `socks5h` so DNS
    // resolves through the proxy rather than locally.
    let https_proxy = read_entry(
        "HTTPSEnable",
        "HTTPSProxy",
        "HTTPSPort",
        "HTTPSUser",
        "http",
    );
    let http_proxy = read_entry("HTTPEnable", "HTTPProxy", "HTTPPort", "HTTPUser", "http");
    let socks_proxy = read_entry(
        "SOCKSEnable",
        "SOCKSProxy",
        "SOCKSPort",
        "SOCKSUser",
        "socks5h",
    );

    let mut no_proxy = Vec::new();
    if let Some(value) = dict.get(&CFString::from_str("ExceptionsList")) {
        if let Some(exceptions) = value.downcast_ref::<CFArray>() {
            for idx in 0..exceptions.len() {
                let item = unsafe { exceptions.value_at_index(idx as isize) };
                if item.is_null() {
                    continue;
                }
                let cf_type: &CFType = unsafe { &*(item.cast::<CFType>()) };
                if let Some(entry) = cf_type.downcast_ref::<CFString>() {
                    let text = entry.to_string();
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        no_proxy.push(trimmed.to_owned());
                    }
                }
            }
        }
    }

    let exclude_simple_hostnames = cf_i64("ExcludeSimpleHostnames") == Some(1);

    SystemProxyConfig {
        http_proxy,
        https_proxy,
        socks_proxy,
        no_proxy,
        exclude_simple_hostnames,
    }
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_proxy_server(raw: &str) -> (Option<String>, Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None, None);
    }
    if !trimmed.contains('=') {
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("socks") {
            return (None, None, normalize_socks_proxy_url(trimmed, false));
        }
        let proxy = normalize_proxy_url(trimmed, false);
        return (proxy.clone(), proxy, None);
    }
    let mut http_proxy = None;
    let mut https_proxy = None;
    let mut socks_proxy = None;
    for part in trimmed.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match key.as_str() {
            "http" => http_proxy = normalize_proxy_url(value, false),
            "https" => https_proxy = normalize_proxy_url(value, false),
            "socks" => socks_proxy = normalize_socks_proxy_url(value, false),
            _ => {}
        }
    }
    (http_proxy, https_proxy, socks_proxy)
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_proxy_override(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(target_os = "windows")]
fn detect_windows_system_proxy() -> SystemProxyConfig {
    use std::ffi::c_void;

    const HKEY_CURRENT_USER: isize = -2147483647isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    fn wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let sub_key = wide_nul(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");

    let read_dword = |name: &str| -> Option<u32> {
        let value_name = wide_nul(name);
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub_key.as_ptr(),
                value_name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        (status == 0).then_some(data)
    };

    let read_string = |name: &str| -> Option<String> {
        let value_name = wide_nul(name);
        let mut size: u32 = 0;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub_key.as_ptr(),
                value_name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if status != 0 || size == 0 || size > 64 * 1024 {
            return None;
        }
        let mut buf: Vec<u16> = vec![0; (size as usize).div_ceil(2)];
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub_key.as_ptr(),
                value_name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16(&buf[..len]).ok()
    };

    if read_dword("ProxyEnable") != Some(1) {
        return SystemProxyConfig::default();
    }
    let Some(server) = read_string("ProxyServer") else {
        return SystemProxyConfig::default();
    };
    let (http_proxy, https_proxy, socks_proxy) = parse_windows_proxy_server(&server);
    let no_proxy = read_string("ProxyOverride")
        .map(|s| parse_windows_proxy_override(&s))
        .unwrap_or_default();
    SystemProxyConfig {
        http_proxy,
        https_proxy,
        socks_proxy,
        no_proxy,
        exclude_simple_hostnames: false,
    }
}

fn read_live_system_proxy() -> SystemProxyConfig {
    #[cfg(target_os = "macos")]
    {
        let macos = detect_macos_system_proxy();
        if macos.has_proxy() {
            return macos;
        }
    }
    #[cfg(target_os = "windows")]
    {
        let windows = detect_windows_system_proxy();
        if windows.has_proxy() {
            return windows;
        }
    }
    detect_env_proxy()
}

/// Reads the live OS system proxy configuration (falling back to standard process
/// proxy environment variables when no OS static proxy is active), cached for 3s
/// and invalidated immediately on proxy/connect errors.
pub fn current_system_proxy() -> SystemProxyConfig {
    let now = Instant::now();
    {
        let guard = crate::lock_or_recover(system_proxy_cache());
        if let Some(cached) = guard.as_ref() {
            if now.duration_since(cached.fetched_at) < SYSTEM_PROXY_CACHE_TTL {
                return cached.config.clone();
            }
        }
    }
    let config = read_live_system_proxy();
    *crate::lock_or_recover(system_proxy_cache()) = Some(CachedSystemProxy {
        config: config.clone(),
        fetched_at: Instant::now(),
    });
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn format_static_proxy_formats_valid_hosts_and_rejects_invalid_entries() {
        assert_eq!(
            format_static_proxy("http", "127.0.0.1", 7890).as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            format_static_proxy("socks5h", "::1", 1080).as_deref(),
            Some("socks5h://[::1]:1080")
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
    fn routes_http_https_and_socks_and_respects_bypass_rules() {
        let cfg = SystemProxyConfig {
            http_proxy: Some("http://127.0.0.1:8080".into()),
            https_proxy: Some("http://127.0.0.1:8443".into()),
            socks_proxy: Some("socks5h://127.0.0.1:1080".into()),
            no_proxy: vec![
                "*.local".into(),
                ".example.com".into(),
                "corp.test".into(),
                "192.168.*".into(),
                "10.0.0.0/8".into(),
                "fd00::/8".into(),
                "exact.host:8443".into(),
                "[::1]:8080".into(),
                "<local>".into(),
            ],
            exclude_simple_hostnames: false,
        };
        assert_eq!(
            cfg.proxy_for_url(&Url::parse("http://public.org/").unwrap())
                .as_deref(),
            Some("http://127.0.0.1:8080")
        );
        assert_eq!(
            cfg.proxy_for_url(&Url::parse("https://public.org/").unwrap())
                .as_deref(),
            Some("http://127.0.0.1:8443")
        );

        let socks_only = SystemProxyConfig {
            socks_proxy: Some("socks5h://127.0.0.1:1080".into()),
            ..SystemProxyConfig::default()
        };
        assert_eq!(
            socks_only
                .proxy_for_url(&Url::parse("https://public.org/").unwrap())
                .as_deref(),
            Some("socks5h://127.0.0.1:1080")
        );
        assert_eq!(
            socks_only
                .proxy_for_url(&Url::parse("http://public.org/").unwrap())
                .as_deref(),
            Some("socks5h://127.0.0.1:1080")
        );

        for bypassed in [
            "http://printer.local/",
            "https://local/",
            "https://sub.example.com/",
            "https://example.com/",
            "https://corp.test/",
            "https://api.corp.test/",
            "http://192.168.1.25/",
            "http://10.42.0.7/",
            "http://[fd00::1]/",
            "https://exact.host:8443/",
            "http://[::1]:8080/",
            "http://intranet/",
        ] {
            assert!(
                cfg.is_bypassed(&Url::parse(bypassed).unwrap()),
                "expected {bypassed} to bypass proxy"
            );
        }

        for proxied in [
            "https://exact.host:443/",
            "http://[::1]:9090/",
            "https://notexample.com/",
            "http://172.16.0.1/",
        ] {
            assert!(
                !cfg.is_bypassed(&Url::parse(proxied).unwrap()),
                "expected {proxied} to use proxy"
            );
        }

        let wildcard_all = SystemProxyConfig {
            http_proxy: Some("http://127.0.0.1:8080".into()),
            no_proxy: vec!["*".into()],
            ..SystemProxyConfig::default()
        };
        assert!(wildcard_all.is_bypassed(&Url::parse("http://public.org/").unwrap()));

        let exclude_simple = SystemProxyConfig {
            http_proxy: Some("http://127.0.0.1:8080".into()),
            exclude_simple_hostnames: true,
            ..SystemProxyConfig::default()
        };
        assert!(exclude_simple.is_bypassed(&Url::parse("http://localhost/").unwrap()));
        assert!(!exclude_simple.is_bypassed(&Url::parse("http://public.org/").unwrap()));
    }

    #[test]
    fn parses_windows_proxy_server_and_override() {
        assert_eq!(
            parse_windows_proxy_server("127.0.0.1:7890"),
            (
                Some("http://127.0.0.1:7890".into()),
                Some("http://127.0.0.1:7890".into()),
                None
            )
        );
        assert_eq!(
            parse_windows_proxy_server(
                "http=127.0.0.1:8080;https=127.0.0.1:8443;socks=127.0.0.1:1080"
            ),
            (
                Some("http://127.0.0.1:8080".into()),
                Some("http://127.0.0.1:8443".into()),
                Some("socks5h://127.0.0.1:1080".into())
            )
        );
        assert_eq!(
            parse_windows_proxy_override("<local>;*.corp.internal; 10.* ;"),
            vec!["<local>", "*.corp.internal", "10.*"]
        );
    }

    #[test]
    fn env_proxy_precedence_and_no_proxy_parsing() {
        let cfg = detect_env_proxy_from(
            Some("https://secure.proxy:8443"),
            None,
            Some("http://fallback.proxy:8080"),
            Some("localhost, .internal.test, 10.0.0.0/8"),
        );
        assert_eq!(
            cfg.https_proxy.as_deref(),
            Some("https://secure.proxy:8443")
        );
        assert_eq!(
            cfg.http_proxy.as_deref(),
            Some("http://fallback.proxy:8080")
        );
        assert_eq!(
            cfg.no_proxy,
            vec!["localhost", ".internal.test", "10.0.0.0/8"]
        );

        let socks_all = detect_env_proxy_from(None, None, Some("socks5h://127.0.0.1:1080"), None);
        assert_eq!(
            socks_all.socks_proxy.as_deref(),
            Some("socks5h://127.0.0.1:1080")
        );
        assert!(socks_all.http_proxy.is_none());
        assert!(socks_all.https_proxy.is_none());

        let with_auth =
            detect_env_proxy_from(Some("http://user:pass@127.0.0.1:7890"), None, None, None);
        assert_eq!(
            with_auth.https_proxy.as_deref(),
            Some("http://user:pass@127.0.0.1:7890")
        );
    }

    #[test]
    fn reqwest_client_routes_via_proxy_and_bypasses_no_proxy_targets() {
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let direct_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let direct_addr = direct_listener.local_addr().unwrap();

        let proxy_hits = Arc::new(AtomicUsize::new(0));
        let direct_hits = Arc::new(AtomicUsize::new(0));
        let proxy_hits_t = proxy_hits.clone();
        let direct_hits_t = direct_hits.clone();

        let respond = |mut stream: std::net::TcpStream, body: &str| {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        };

        let proxy_thread = std::thread::spawn(move || {
            let (stream, _) = proxy_listener.accept().unwrap();
            proxy_hits_t.fetch_add(1, Ordering::SeqCst);
            respond(stream, "via-proxy");
        });
        let direct_thread = std::thread::spawn(move || {
            let (stream, _) = direct_listener.accept().unwrap();
            direct_hits_t.fetch_add(1, Ordering::SeqCst);
            respond(stream, "direct");
        });

        let cfg = SystemProxyConfig {
            http_proxy: Some(format!("http://{proxy_addr}")),
            no_proxy: vec![format!("127.0.0.1:{}", direct_addr.port())],
            ..SystemProxyConfig::default()
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .no_proxy()
            .proxy(cfg.to_reqwest_proxy().unwrap())
            .build()
            .unwrap();

        tauri::async_runtime::block_on(async {
            let proxied_body = client
                .get("http://public.example.test/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert_eq!(proxied_body, "via-proxy");

            let direct_body = client
                .get(format!("http://{direct_addr}/"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert_eq!(direct_body, "direct");
        });

        proxy_thread.join().unwrap();
        direct_thread.join().unwrap();
        assert_eq!(proxy_hits.load(Ordering::SeqCst), 1);
        assert_eq!(direct_hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn system_proxy_cache_reuses_within_ttl_and_invalidates_immediately() {
        let sentinel = SystemProxyConfig {
            http_proxy: Some("http://127.0.0.1:9999".into()),
            ..SystemProxyConfig::default()
        };
        *crate::lock_or_recover(system_proxy_cache()) = Some(CachedSystemProxy {
            config: sentinel.clone(),
            fetched_at: Instant::now(),
        });
        assert_eq!(current_system_proxy(), sentinel);

        // Once expired (>3s), the next lookup refreshes from live OS/env settings.
        *crate::lock_or_recover(system_proxy_cache()) = Some(CachedSystemProxy {
            config: sentinel.clone(),
            fetched_at: Instant::now() - SYSTEM_PROXY_CACHE_TTL - Duration::from_millis(50),
        });
        let refreshed = current_system_proxy();
        assert_ne!(refreshed, sentinel);

        // Explicit invalidation clears the cached entry immediately.
        *crate::lock_or_recover(system_proxy_cache()) = Some(CachedSystemProxy {
            config: sentinel.clone(),
            fetched_at: Instant::now(),
        });
        invalidate_system_proxy_cache();
        assert!(crate::lock_or_recover(system_proxy_cache()).is_none());
        assert_ne!(current_system_proxy(), sentinel);
    }
}
