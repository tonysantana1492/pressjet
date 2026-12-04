//! Wall-clock time for signing and certificate validation.

use std::time::SystemTime;

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) fn now() -> SystemTime {
    SystemTime::now()
}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) fn now() -> SystemTime {
    use std::time::{Duration, UNIX_EPOCH};

    // The bare WebAssembly target has no system clock in std.
    let millis = js_sys::Date::now() as i64;
    let elapsed = Duration::from_millis(millis.unsigned_abs());
    if millis < 0 { UNIX_EPOCH - elapsed } else { UNIX_EPOCH + elapsed }
}
