pub mod clipboard;
pub mod database;
pub mod model;
pub mod net_proxy;
pub mod shortcuts;
pub mod sieve_cache;
pub mod theme;
pub mod translation;

pub fn lock_or_recover<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Restricts WebView navigations to Nami's bundled app origins and `about:blank`
/// (plus the local Vite dev server in debug builds).
pub fn is_allowed_app_navigation(url: &tauri::Url) -> bool {
    if url.as_str() == "about:blank" {
        return true;
    }
    let scheme = url.scheme();
    let host = url.host_str();
    if scheme == "tauri" && host == Some("localhost") {
        return true;
    }
    if matches!(scheme, "http" | "https") && host == Some("tauri.localhost") {
        return true;
    }
    #[cfg(debug_assertions)]
    if scheme == "http" && matches!(host, Some("localhost" | "127.0.0.1")) {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{is_allowed_app_navigation, lock_or_recover};
    use std::sync::{Arc, Mutex};

    #[test]
    fn lock_or_recover_recovers_poisoned_mutex() {
        let mutex = Arc::new(Mutex::new(41_u32));
        let poisoned = Arc::clone(&mutex);
        let handle = std::thread::spawn(move || {
            let mut guard = poisoned.lock().unwrap();
            *guard = 42;
            panic!("intentional poison");
        });
        assert!(handle.join().is_err());
        assert!(mutex.is_poisoned());
        let guard = lock_or_recover(&mutex);
        assert_eq!(*guard, 42);
    }

    #[test]
    fn allowed_app_navigation_accepts_app_origins_and_rejects_external_or_unsafe_schemes() {
        for allowed in [
            "about:blank",
            "tauri://localhost/index.html",
            "tauri://localhost",
            "http://tauri.localhost/index.html",
            "https://tauri.localhost/index.html",
        ] {
            let url = tauri::Url::parse(allowed).unwrap();
            assert!(is_allowed_app_navigation(&url), "should allow {allowed}");
        }

        for dev_url in ["http://localhost:5173/", "http://127.0.0.1:5173/index.html"] {
            let url = tauri::Url::parse(dev_url).unwrap();
            assert_eq!(
                is_allowed_app_navigation(&url),
                cfg!(debug_assertions),
                "dev origin handling for {dev_url}"
            );
        }

        for denied in [
            "https://example.com/",
            "http://example.com/",
            "https://localhost:5173/",
            "https://127.0.0.1:5173/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<h1>hi</h1>",
            "tauri://evil.localhost/index.html",
            "https://sub.tauri.localhost/index.html",
        ] {
            let url = tauri::Url::parse(denied).unwrap();
            assert!(!is_allowed_app_navigation(&url), "should deny {denied}");
        }
    }
}
