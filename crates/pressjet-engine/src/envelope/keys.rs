//! The key ring that protects envelope state and invitations. Secrets never leave it.

use std::collections::BTreeMap;
use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::Sha256;

use super::EnvelopeError;

type HmacSha256 = Hmac<Sha256>;

const MAX_KEYS: usize = 32;
const MAX_KID_CHARS: usize = 32;

/// What a MAC is for. Each purpose has its own subkey, so a MAC of one never verifies as the
/// other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    State,
    Invitation,
}

impl Purpose {
    fn label(self) -> &'static [u8] {
        match self {
            Self::State => b"pressjet-signing-state-key-v1\0",
            Self::Invitation => b"pressjet-signing-invitation-key-v1\0",
        }
    }
}

struct Subkeys {
    state: [u8; 32],
    invitation: [u8; 32],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    current: String,
    #[serde(deserialize_with = "unique_keys")]
    keys: BTreeMap<String, String>,
}

/// Reads a map and refuses a repeated key, where serde would keep the last value.
fn unique_keys<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Unique;

    impl<'de> serde::de::Visitor<'de> for Unique {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a map of key ids to secrets")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut keys = BTreeMap::new();
            while let Some((kid, secret)) = map.next_entry::<String, String>()? {
                if keys.insert(kid, secret).is_some() {
                    return Err(serde::de::Error::custom("duplicate key id"));
                }
            }
            Ok(keys)
        }
    }

    deserializer.deserialize_map(Unique)
}

/// The secrets of an integrator, by key id, and which one issues new tokens and seals.
pub struct KeyRing {
    current: String,
    keys: BTreeMap<String, Subkeys>,
}

fn hmac(key: &[u8]) -> HmacSha256 {
    HmacSha256::new_from_slice(key).expect("HMAC takes keys of any length")
}

impl KeyRing {
    /// Reads `{"current": kid, "keys": {kid: base64url secret of 32 bytes}}`. Any defect
    /// answers `signing_keys_not_configured`.
    pub fn from_json(bytes: &[u8]) -> Result<KeyRing, EnvelopeError> {
        Self::parse(bytes).map_err(|_| EnvelopeError::SigningKeysNotConfigured)
    }

    /// Why `bytes` is not a key ring, for the operator at boot. The reason names the defect and,
    /// at most, a well-formed key id; it never holds a secret or any other text of the file.
    pub fn defect(bytes: &[u8]) -> Result<(), String> {
        Self::parse(bytes).map(|_| ())
    }

    fn parse(bytes: &[u8]) -> Result<KeyRing, String> {
        // A serde message may quote the text it refused, so none of it is passed on.
        let file: File = serde_json::from_slice(bytes).map_err(|error| {
            if error.to_string().starts_with("duplicate key id") {
                "a key id appears twice".to_owned()
            } else {
                "not JSON of the form {\"current\": kid, \"keys\": {kid: secret}}".to_owned()
            }
        })?;
        if file.keys.is_empty() || file.keys.len() > MAX_KEYS {
            return Err(format!("it needs 1 to {MAX_KEYS} keys"));
        }
        if !file.keys.contains_key(&file.current) {
            return Err("\"current\" names no key of \"keys\"".to_owned());
        }
        let mut keys = BTreeMap::new();
        for (kid, secret) in file.keys {
            let valid_kid = (1..=MAX_KID_CHARS).contains(&kid.len())
                && kid
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));
            if !valid_kid {
                return Err(format!(
                    "a key id is not 1 to {MAX_KID_CHARS} letters, digits, '.', '_' or '-'"
                ));
            }
            let secret = URL_SAFE_NO_PAD
                .decode(secret)
                .ok()
                .filter(|secret| secret.len() == 32)
                .ok_or_else(|| {
                    format!("the secret of key \"{kid}\" is not 32 bytes of base64url")
                })?;
            let derive = |purpose: Purpose| {
                let mut mac = hmac(&secret);
                mac.update(purpose.label());
                <[u8; 32]>::from(mac.finalize().into_bytes())
            };
            let subkeys =
                Subkeys { state: derive(Purpose::State), invitation: derive(Purpose::Invitation) };
            keys.insert(kid, subkeys);
        }
        Ok(KeyRing { current: file.current, keys })
    }

    /// The key id that issues new tokens and seals.
    pub fn current(&self) -> &str {
        &self.current
    }

    fn keyed(&self, kid: &str, purpose: Purpose, parts: &[&[u8]]) -> Option<HmacSha256> {
        let keys = self.keys.get(kid)?;
        let mut mac = hmac(match purpose {
            Purpose::State => &keys.state,
            Purpose::Invitation => &keys.invitation,
        });
        // The parts are fed as plain concatenation, so an outside verifier can reproduce the MAC.
        // Callers carry the domain string and any separators themselves.
        for part in parts {
            mac.update(part);
        }
        Some(mac)
    }

    pub(crate) fn mac(&self, kid: &str, purpose: Purpose, parts: &[&[u8]]) -> Option<[u8; 32]> {
        Some(self.keyed(kid, purpose, parts)?.finalize().into_bytes().into())
    }

    /// Checks `mac` in constant time. An unknown kid or a MAC of the wrong length is `false`.
    pub(crate) fn verify(&self, kid: &str, purpose: Purpose, parts: &[&[u8]], mac: &[u8]) -> bool {
        self.keyed(kid, purpose, parts).is_some_and(|expected| expected.verify_slice(mac).is_ok())
    }
}

impl fmt::Debug for KeyRing {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeyRing")
            .field("current", &self.current)
            .field("kids", &self.keys.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}
