//! Render tickets: short-lived credentials a backend obtains with its secret key and hands to a
//! browser, which may then render exactly what the ticket names and nothing else.
//!
//! A ticket is `pj_tk_<payload>.<mac>`: the payload is base64url JSON naming the issuing key, the
//! operation, the template, the SHA-256 of the approved body, the browser origin and the expiry; the
//! MAC is HMAC-SHA256 under one of the deployment's ticket keys (`PRESSJET_TICKET_KEYS`). Nothing
//! is stored, so any replica with the same keys accepts it until it expires.

use std::collections::HashMap;
use std::env;
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use pressjet_engine::Operation;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const PREFIX: &str = "pj_tk_";
pub const VARIABLE: &str = "PRESSJET_TICKET_KEYS";
const DOMAIN: &[u8] = b"pressjet-ticket-v1\0";
const KEY_BYTES: usize = 32;
const MAXIMUM_KEYS: usize = 8;
/// Longer than any ticket this server issues; a longer one is refused before any work.
const MAXIMUM_TICKET_BYTES: usize = 8192;
/// The largest body a link ticket carries, so its URL stays under common proxy limits.
pub const MAXIMUM_LINK_BODY_BYTES: usize = 4096;
/// The operation of a ticket that opens one durable job's PDF.
pub const JOB_PDF: &str = "job-pdf";
/// The variable that lets single-use tickets be remembered in memory, for one replica.
pub const SINGLE_USE_VARIABLE: &str = "PRESSJET_TICKET_SINGLE_USE";
pub const DEFAULT_LIFETIME_SECONDS: u64 = 300;
pub const MAXIMUM_LIFETIME_SECONDS: u64 = 3600;

/// The operations a ticket may carry: rendering and checking. A ticket never signs, merges,
/// redacts, reaches the envelope API or the durable jobs.
pub const OPERATIONS: [Operation; 5] = [
    Operation::Generate,
    Operation::Html,
    Operation::Preview,
    Operation::Check,
    Operation::TemplateRender,
];

/// What a ticket allows, as its payload states it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claims {
    pub v: u8,
    /// The ticket key that signed it: the first 8 hex digits of the key's SHA-256.
    pub kid: String,
    /// The SHA-256 of the issuing API key, base64url: the key ring finds the issuer by it.
    pub key: String,
    /// The operation's name, as the key file names it.
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// The hex SHA-256 of the only request body the ticket accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// The only `Origin` the ticket accepts, and the one its answers name in CORS headers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Expiry, in Unix seconds.
    pub exp: u64,
    /// A single-use ticket's id: its first successful answer spends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jti: Option<String>,
    /// A link ticket's pinned body, so the ticket alone is the request (`GET /v1/tickets/…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The durable job a `job-pdf` ticket opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// The file name a link's answer suggests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

impl Claims {
    /// The issuing key's digest, when the payload names one.
    pub fn issuer(&self) -> Option<[u8; 32]> {
        URL_SAFE_NO_PAD.decode(&self.key).ok()?.try_into().ok()
    }

    /// Whether `body` is the one the ticket pinned, or it pinned none.
    pub fn accepts_body(&self, body: &[u8]) -> bool {
        self.accepts_digest(&Sha256::digest(body).into())
    }

    /// As [`Self::accepts_body`], for a body hashed as it arrived.
    pub fn accepts_digest(&self, sha256: &[u8; 32]) -> bool {
        self.sha256.as_deref().is_none_or(|expected| expected == hex(sha256))
    }
}

/// Why a presented ticket is refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not a ticket of this deployment: malformed, tampered with, or signed by an unknown key.
    Invalid,
    /// Authentic but past its expiry; the claims say which origin may learn so.
    Expired(Box<Claims>),
}

struct TicketKey {
    id: String,
    secret: Zeroizing<[u8; KEY_BYTES]>,
}

impl TicketKey {
    fn mac(&self, payload: &str) -> [u8; 32] {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_slice())
            .expect("HMAC accepts a 32-byte key");
        mac.update(DOMAIN);
        mac.update(payload.as_bytes());
        mac.finalize().into_bytes().into()
    }
}

/// The deployment's ticket keys: the first signs, every one verifies.
pub struct TicketKeys {
    keys: Vec<TicketKey>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl TicketKeys {
    pub fn parse(text: &str) -> Result<TicketKeys, String> {
        let mut keys = Vec::new();

        for (index, item) in text.split(',').map(str::trim).enumerate() {
            let bytes = Zeroizing::new(
                STANDARD
                    .decode(item)
                    .map_err(|_| format!("{VARIABLE}: key {} is not base64", index + 1))?,
            );
            let secret: [u8; KEY_BYTES] = bytes.as_slice().try_into().map_err(|_| {
                format!("{VARIABLE}: key {} must be {KEY_BYTES} bytes, base64", index + 1)
            })?;
            let id = hex(&Sha256::digest(secret)[..4]);

            if keys.iter().any(|key: &TicketKey| key.id == id) {
                return Err(format!("{VARIABLE}: key {} is listed twice", index + 1));
            }

            keys.push(TicketKey { id, secret: Zeroizing::new(secret) });
        }

        if keys.len() > MAXIMUM_KEYS {
            return Err(format!("{VARIABLE}: at most {MAXIMUM_KEYS} keys"));
        }

        Ok(TicketKeys { keys })
    }

    pub fn from_environment() -> Result<Option<TicketKeys>, String> {
        match env::var(VARIABLE) {
            Ok(text) if !text.trim().is_empty() => Self::parse(&text).map(Some),
            Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
            Err(env::VarError::NotUnicode(_)) => Err(format!("{VARIABLE} is not text")),
        }
    }

    /// The id of the key new tickets are signed with.
    pub fn current_id(&self) -> &str {
        &self.keys[0].id
    }

    /// A ticket for `claims`, signed with the first key. The caller sets `kid` to
    /// [`TicketKeys::current_id`].
    pub fn issue(&self, claims: &Claims) -> String {
        let json = serde_json::to_vec(claims).expect("claims serialize");
        let payload = URL_SAFE_NO_PAD.encode(json);
        let mac = URL_SAFE_NO_PAD.encode(self.keys[0].mac(&payload));

        format!("{PREFIX}{payload}.{mac}")
    }

    /// The claims of a ticket this deployment signed and that has not expired at `now`.
    pub fn check(&self, ticket: &str, now: u64) -> Result<Claims, Refusal> {
        if ticket.len() > MAXIMUM_TICKET_BYTES {
            return Err(Refusal::Invalid);
        }

        let (payload, mac) = ticket
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.split_once('.'))
            .ok_or(Refusal::Invalid)?;
        let presented = URL_SAFE_NO_PAD.decode(mac).map_err(|_| Refusal::Invalid)?;
        // Every key is tried, in constant time each, before anything in the payload is read.
        let signer = self
            .keys
            .iter()
            .find(|key| bool::from(key.mac(payload).as_slice().ct_eq(&presented)))
            .ok_or(Refusal::Invalid)?;
        let claims: Claims = URL_SAFE_NO_PAD
            .decode(payload)
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .ok_or(Refusal::Invalid)?;

        if claims.v != 1 || claims.kid != signer.id {
            return Err(Refusal::Invalid);
        }

        if claims.exp <= now {
            return Err(Refusal::Expired(Box::new(claims)));
        }

        Ok(claims)
    }
}

/// The route a rendering ticket opens.
pub fn path(operation: Operation, template: Option<&str>) -> String {
    match template {
        Some(id) => format!("/v1/templates/{id}/render"),
        None => operation.path().to_owned(),
    }
}

/// A file name safe to put in `Content-Disposition` as it is.
pub fn valid_filename(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && !name.starts_with('.')
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._- ".contains(&byte))
}

/// A new random id for a single-use ticket.
pub fn new_ticket_id() -> Result<String, String> {
    let mut id = [0u8; 16];

    getrandom::fill(&mut id).map_err(|_| "The system random source failed".to_string())?;

    Ok(URL_SAFE_NO_PAD.encode(id))
}

/// Single-use tickets this process has seen spent, until they expire. Right for one replica only:
/// with several, the durable jobs database remembers them for all.
#[derive(Default)]
pub struct MemoryUses(Mutex<HashMap<String, u64>>);

impl MemoryUses {
    /// Records the ticket as spent; false when it already was.
    pub fn claim(&self, id: &str, expires: u64, now: u64) -> bool {
        let mut spent = self.0.lock().expect("spent tickets");

        spent.retain(|_, expiry| *expiry > now);

        if spent.contains_key(id) {
            return false;
        }

        spent.insert(id.to_owned(), expires);
        true
    }

    /// Gives the ticket back, after a request that did not get its answer.
    pub fn release(&self, id: &str) {
        self.0.lock().expect("spent tickets").remove(id);
    }
}

/// A new ticket key, base64, for `PRESSJET_TICKET_KEYS`.
pub fn new_key() -> Result<String, String> {
    let mut secret = Zeroizing::new([0u8; KEY_BYTES]);

    getrandom::fill(secret.as_mut_slice())
        .map_err(|_| "The system random source failed".to_string())?;

    Ok(STANDARD.encode(secret.as_slice()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(count: usize) -> (TicketKeys, Vec<String>) {
        let secrets: Vec<String> = (0..count).map(|_| new_key().unwrap()).collect();

        (TicketKeys::parse(&secrets.join(",")).unwrap(), secrets)
    }

    fn claims(keys: &TicketKeys, exp: u64) -> Claims {
        Claims {
            v: 1,
            kid: keys.current_id().to_owned(),
            key: URL_SAFE_NO_PAD.encode([7u8; 32]),
            op: "template-render".into(),
            template: Some("invoice".into()),
            sha256: Some(hex(&Sha256::digest(b"{\"version\":1}"))),
            origin: Some("https://app.example.com".into()),
            exp,
            jti: None,
            body: None,
            job: None,
            filename: None,
        }
    }

    #[test]
    fn a_ticket_carries_its_claims_until_it_expires() {
        let (keys, _) = ring(1);
        let claims = claims(&keys, 1_000);
        let ticket = keys.issue(&claims);

        assert!(ticket.starts_with(PREFIX));
        assert_eq!(keys.check(&ticket, 999), Ok(claims.clone()));
        assert_eq!(keys.check(&ticket, 1_000), Err(Refusal::Expired(Box::new(claims.clone()))));
        assert_eq!(claims.issuer(), Some([7u8; 32]));
        assert!(claims.accepts_body(b"{\"version\":1}"));
        assert!(!claims.accepts_body(b"{\"version\": 1}"));
    }

    #[test]
    fn a_changed_payload_or_another_deployment_is_refused() {
        let (keys, _) = ring(1);
        let (other, _) = ring(1);
        let ticket = keys.issue(&claims(&keys, 1_000));
        let (payload, mac) = ticket.strip_prefix(PREFIX).unwrap().split_once('.').unwrap();
        let mut forged: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();

        forged["op"] = "sign".into();
        let forged = format!(
            "{PREFIX}{}.{mac}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&forged).unwrap())
        );

        assert_eq!(keys.check(&forged, 1), Err(Refusal::Invalid));
        assert_eq!(other.check(&ticket, 1), Err(Refusal::Invalid));
        assert_eq!(keys.check(&ticket.replace(PREFIX, "pj_sk_"), 1), Err(Refusal::Invalid));
        assert_eq!(keys.check(&format!("{ticket}x"), 1), Err(Refusal::Invalid));
        assert_eq!(keys.check(&"a".repeat(MAXIMUM_TICKET_BYTES + 1), 1), Err(Refusal::Invalid));
    }

    #[test]
    fn rotation_keeps_tickets_of_every_listed_key() {
        let (old, secrets) = ring(1);
        let ticket = old.issue(&claims(&old, 1_000));
        let rotated = TicketKeys::parse(&format!("{},{}", new_key().unwrap(), secrets[0])).unwrap();

        assert_ne!(rotated.current_id(), old.current_id());
        assert!(rotated.check(&ticket, 1).is_ok());

        // Once the old key is removed, its tickets stop working.
        let (later, _) = ring(1);
        assert_eq!(later.check(&ticket, 1), Err(Refusal::Invalid));
    }

    #[test]
    fn a_ticket_names_the_key_that_signed_it() {
        let (keys, _) = ring(2);
        let mut wrong = claims(&keys, 1_000);

        wrong.kid = "00000000".into();
        assert_eq!(keys.check(&keys.issue(&wrong), 1), Err(Refusal::Invalid));
    }

    #[test]
    fn a_single_use_ticket_is_spent_once_until_released_or_expired() {
        let uses = MemoryUses::default();

        assert!(uses.claim("a", 10, 1));
        assert!(!uses.claim("a", 10, 2));
        uses.release("a");
        assert!(uses.claim("a", 10, 3));
        // An expired entry is forgotten; the ticket itself is refused as expired by then.
        assert!(uses.claim("a", 20, 10));
        assert_ne!(new_ticket_id().unwrap(), new_ticket_id().unwrap());
    }

    #[test]
    fn link_file_names_are_plain() {
        assert!(valid_filename("invoice 604.pdf"));
        for name in ["", ".hidden", "a\"b.pdf", "a/b.pdf", "a;b", &"x".repeat(101)] {
            assert!(!valid_filename(name), "{name}");
        }
    }

    #[test]
    fn refuses_unclear_key_lists() {
        assert!(TicketKeys::parse("not base64!").is_err());
        assert!(TicketKeys::parse(&STANDARD.encode([1u8; 16])).is_err());

        let key = new_key().unwrap();

        assert!(TicketKeys::parse(&format!("{key},{key}")).is_err());
        assert!(TicketKeys::parse(&vec![key; 1].join(",")).is_ok());
        assert!(
            TicketKeys::parse(&(0..9).map(|_| new_key().unwrap()).collect::<Vec<_>>().join(","))
                .is_err()
        );
    }
}
