pub mod clipboard;
pub mod database;
pub mod model;
pub mod net_proxy;
pub mod shortcuts;
pub mod sieve_cache;
pub mod theme;
pub mod translation;

pub const APP_BUNDLE_ID: &str = "com.namipaste.nami";

pub fn lock_or_recover<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Atomically replaces `to` with `from`, overwriting any existing file at `to` on all platforms.
pub fn replace_file_atomic(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let from_w: Vec<u16> = from
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let to_w: Vec<u16> = to
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MoveFileExW(
                PCWSTR(from_w.as_ptr()),
                PCWSTR(to_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|_| std::io::Error::last_os_error())
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::fs::rename(from, to)
    }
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
    fn replace_file_atomic_overwrites_existing_target() {
        let dir = std::env::temp_dir().join(format!("nami-replace-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("temp.txt");
        let dst = dir.join("target.txt");
        std::fs::write(&dst, b"old").unwrap();
        std::fs::write(&src, b"new").unwrap();
        super::replace_file_atomic(&src, &dst).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"new");
        assert!(!src.exists());
        let _ = std::fs::remove_dir_all(&dir);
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
