use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

fn token(secret: &[u8], domain: &[u8], participant: &str, nonce: &str) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts this key length");
    mac.update(domain);
    mac.update(participant.as_bytes());
    mac.update(b"\0");
    mac.update(nonce.as_bytes());
    mac.finalize().into_bytes().into()
}

pub(super) fn code(secret: &[u8], participant: &str, nonce: &str) -> String {
    let digest = token(secret, b"pressjet-cloud-email-code-v1\0", participant, nonce);
    let number = u64::from_be_bytes(digest[..8].try_into().expect("eight bytes"));
    format!("{:08}", number % 100_000_000)
}

pub(super) fn proof(secret: &[u8], participant: &str, nonce: &str) -> String {
    URL_SAFE_NO_PAD.encode(token(secret, b"pressjet-cloud-email-proof-v1\0", participant, nonce))
}
