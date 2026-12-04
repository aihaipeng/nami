use std::fmt::Write;

const PROXY_ENV_KEYS: [&str; 8] = [
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

#[cfg(target_os = "macos")]
fn append_macos_system_proxies(out: &mut String) {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
    use std::{ffi::c_void, ptr::NonNull};

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCopyProxies(store: *const c_void) -> *const CFDictionary;
    }

    const INT_KEYS: [&str; 6] = [
        "HTTPEnable",
        "HTTPPort",
        "HTTPSEnable",
        "HTTPSPort",
        "SOCKSEnable",
        "SOCKSPort",
    ];
    const EXTRA_INT_KEYS: [&str; 3] = [
        "ProxyAutoConfigEnable",
        "ProxyAutoDiscoveryEnable",
        "ExcludeSimpleHostnames",
    ];
    const STR_KEYS: [&str; 4] = [
        "HTTPProxy",
        "HTTPSProxy",
        "SOCKSProxy",
        "ProxyAutoConfigURLString",
    ];

    let Some(ptr) = NonNull::new(unsafe { SCDynamicStoreCopyProxies(std::ptr::null()) }.cast_mut())
    else {
        return;
    };
    let dict: CFRetained<CFDictionary> = unsafe { CFRetained::from_raw(ptr) };
    let dict: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(dict) };

    for key in INT_KEYS.into_iter().chain(EXTRA_INT_KEYS) {
        let cf_key = CFString::from_str(key);
        if let Some(num) = dict
            .get(&cf_key)
            .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
        {
            let _ = write!(out, "{key}={num};");
        }
    }
    for key in STR_KEYS {
        let cf_key = CFString::from_str(key);
        if let Some(v) = dict.get(&cf_key) {
            if let Some(val) = v.downcast_ref::<CFString>() {
                let _ = write!(out, "{key}={val};");
            }
        }
    }
}

/// Returns a deterministic snapshot signature of the active OS and environment proxy configuration.
///
/// Clients that follow the system proxy include this signature in their cache keys so toggling
/// system proxies immediately creates a fresh `reqwest::Client`.
pub fn system_proxy_signature() -> String {
    let mut sig = String::with_capacity(128);
    #[cfg(target_os = "macos")]
    append_macos_system_proxies(&mut sig);

    for key in PROXY_ENV_KEYS {
        if let Some(val) = std::env::var_os(key) {
            if !val.is_empty() {
                let _ = write!(sig, "{key}={};", val.to_string_lossy());
            }
        }
    }
    sig
}

#[cfg(test)]
mod tests {
    use super::system_proxy_signature;

    #[test]
    fn system_proxy_signature_is_deterministic_within_unchanged_process() {
        let first = system_proxy_signature();
        let second = system_proxy_signature();
        assert_eq!(first, second);
    }
}
