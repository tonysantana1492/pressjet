//! Fixtures shared by the envelope tests.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::envelope::{Instant, KeyRing};

pub(crate) fn ring_json(current: &str) -> Vec<u8> {
    let a = URL_SAFE_NO_PAD.encode([1u8; 32]);
    let b = URL_SAFE_NO_PAD.encode([2u8; 32]);
    format!(r#"{{"current":"{current}","keys":{{"a":"{a}","b":"{b}"}}}}"#).into_bytes()
}

/// A ring with kids `a` (32 bytes of 0x01) and `b` (32 bytes of 0x02); `a` is current.
pub(crate) fn keys() -> KeyRing {
    KeyRing::from_json(&ring_json("a")).unwrap()
}

/// The same keys with `b` current.
pub(crate) fn keys_rotated() -> KeyRing {
    KeyRing::from_json(&ring_json("b")).unwrap()
}

/// An instant from its RFC 3339 spelling (used by the tests of later tasks).
#[allow(dead_code)]
pub(crate) fn t(text: &str) -> Instant {
    Instant::parse(text).unwrap()
}
