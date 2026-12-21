//! Logging helpers. The core never panics on unknown input, so a strange game
//! can't bring the app down: it logs a warning once and carries on.

/// Logs a `tracing` warning the first time this call site is reached, then
/// stays silent, so an unhandled register hit every frame can't flood the log.
macro_rules! warn_once {
    ($($arg:tt)*) => {{
        static WARNED: ::std::sync::atomic::AtomicBool = ::std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, ::std::sync::atomic::Ordering::Relaxed) {
            ::tracing::warn!($($arg)*);
        }
    }};
}
