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

#[cfg(test)]
mod tests {
    use super::lock_or_recover;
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
}
