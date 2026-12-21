//! API keys: what each one may do, and the key file that lists them.
//!
//! A key is a random secret the caller sends as `Authorization: Bearer <key>`. The server keeps
//! only the SHA-256 of each key, so a leaked key file or memory dump does not reveal a usable key.
//!
//! Two kinds exist, told apart by their prefix:
//! - `pj_sk_` secret keys, for servers. They may call every operation the file allows; without
//!   an `operations` list, every operation except `sign` and `signing`, which a key gets only by
//!   listing them.
//! - `pj_pk_` publishable keys, for browsers. They work only from the origins they list, and by
//!   default only for `generate`, `preview`, `check` and `verify`, so one copied from a web page is
//!   of little use. They can never `sign`, run `signing` or `template-render`, or sign
//!   verification codes.
//!
//! Verification codes are signed only for keys with the `verification:sign` capability
//! (`signVerificationCodes` in the file): secret keys have it unless their entry sets it to
//! `false`; publishable keys never do, so their documents carry unsigned codes.
//!
//! The key file is JSON:
//!
//! ```json
//! { "keys": [
//!   { "id": "acme-backend", "hash": "sha256:…", "rateLimit": { "perMinute": 600, "burst": 100 } },
//!   { "id": "acme-web", "hash": "sha256:…", "allowedOrigins": ["https://app.acme.com"] }
//! ] }
//! ```

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use pressjet_engine::Operation;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const SECRET_PREFIX: &str = "pj_sk_";
pub const PUBLISHABLE_PREFIX: &str = "pj_pk_";
const HASH_PREFIX: &str = "sha256:";
const MAXIMUM_ID_LENGTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateLimit {
    pub per_minute: u32,
    pub burst: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Secret,
    Publishable,
}

/// One key as the server knows it, without its secret.
#[derive(Debug, PartialEq, Eq)]
pub struct Key {
    pub cache_scope: Digest32,
    /// A stable name for logs, metrics and rate limits. Never the secret.
    pub id: String,
    pub kind: Kind,
    /// The operations this key may call.
    pub operations: Vec<Operation>,
    /// Exact origins such as `https://app.example.com`. Required for a publishable key.
    pub allowed_origins: Vec<String>,
    pub rate_limit: Option<RateLimit>,
    /// Requests this key may have admitted at once; `None` uses the server's default.
    pub maximum_concurrent: Option<usize>,
    /// The `verification:sign` capability: whether the verification codes of this key's
    /// documents are signed, for its own key scope.
    pub sign_verification_codes: bool,
    /// What this key's rate limit is counted under, when that is not `id`: a key of the database
    /// shares its project's `id` with the project's other keys but has a limit of its own.
    pub rate_scope: Option<String>,
    /// The organization and plan of a key of the database; `None` for key files.
    pub tenant: Option<Arc<crate::tenancy::Tenant>>,
}

impl Key {
    /// The name this key's rate limit is counted under.
    pub fn rate_bucket(&self) -> &str {
        self.rate_scope.as_deref().unwrap_or(&self.id)
    }

    pub fn allows(&self, operation: Operation) -> bool {
        self.operations.contains(&operation)
    }

    pub fn allows_origin(&self, origin: &str) -> bool {
        self.allowed_origins.iter().any(|allowed| allowed == origin)
    }

    /// The scope this key's verification codes are signed for: the first 8 bytes of the SHA-256
    /// of the key (16 hex digits, the start of its `hash` in the key file), or `None` when the
    /// key may not obtain signed codes.
    pub fn verification_scope(&self) -> Option<[u8; 8]> {
        self.sign_verification_codes.then(|| verification_scope(&self.cache_scope))
    }
}

/// The verification key scope of a credential digest: its first 8 bytes.
pub fn verification_scope(digest: &Digest32) -> [u8; 8] {
    let mut scope = [0; 8];

    scope.copy_from_slice(&digest[..8]);
    scope
}

pub type Digest32 = [u8; 32];

/// Every key the server accepts, found by the digest of the presented secret.
#[derive(Default)]
pub struct KeyRing {
    keys: HashMap<Digest32, Arc<Key>>,
    /// File keys must start with the prefix of their kind; the single key may be any string.
    require_prefix: bool,
}

pub fn digest(secret: &str) -> Digest32 {
    Sha256::digest(secret.as_bytes()).into()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse_hex(text: &str) -> Option<Digest32> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }

    let mut digest = [0u8; 32];

    for (index, slot) in digest.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }

    Some(digest)
}

pub fn operation_name(operation: Operation) -> &'static str {
    if operation == Operation::TemplateRender {
        "template-render"
    } else {
        operation.path().trim_start_matches("/v1/")
    }
}

pub(crate) fn operation_from_name(name: &str) -> Option<Operation> {
    Operation::ALL.into_iter().find(|operation| operation_name(*operation) == name)
}

/// Operations a key file entry may name but a key gets only when its entry lists them: both use
/// the server's signing certificate (`signing` certifies sealed envelopes and voided copies).
const OPT_IN_OPERATIONS: [Operation; 2] = [Operation::Sign, Operation::Signing];

pub(crate) fn default_operations(kind: Kind) -> Vec<Operation> {
    match kind {
        Kind::Secret => Operation::ALL
            .into_iter()
            .filter(|operation| !OPT_IN_OPERATIONS.contains(operation))
            .collect(),
        Kind::Publishable => {
            vec![Operation::Generate, Operation::Preview, Operation::Check, Operation::Verify]
        }
    }
}

fn read_rate_limit(value: Option<&Value>, at: &str) -> Result<Option<RateLimit>, String> {
    let Some(value) = value else { return Ok(None) };
    let fields = value.as_object().ok_or_else(|| format!("{at}: rateLimit must be an object"))?;
    let number = |name: &str| {
        fields
            .get(name)
            .and_then(Value::as_u64)
            .filter(|number| *number >= 1 && *number <= 1_000_000)
    };

    let per_minute = number("perMinute")
        .ok_or_else(|| format!("{at}: rateLimit.perMinute must be 1 to 1000000"))?;
    let burst = match fields.get("burst") {
        None => per_minute.div_ceil(6),
        Some(_) => {
            number("burst").ok_or_else(|| format!("{at}: rateLimit.burst must be 1 to 1000000"))?
        }
    };

    if let Some(key) = fields.keys().find(|key| !["perMinute", "burst"].contains(&key.as_str())) {
        return Err(format!("{at}: unknown rateLimit field \"{key}\""));
    }

    Ok(Some(RateLimit { per_minute: per_minute as u32, burst: burst as u32 }))
}

fn strings(value: Option<&Value>, at: &str, name: &str) -> Result<Option<Vec<String>>, String> {
    let Some(value) = value else { return Ok(None) };
    let items = value.as_array().ok_or_else(|| format!("{at}: {name} must be a list"))?;

    items
        .iter()
        .map(|item| {
            item.as_str().map(str::to_owned).ok_or_else(|| format!("{at}: {name} holds strings"))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

pub(crate) fn valid_origin(origin: &str) -> bool {
    let rest = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"));

    rest.is_some_and(|host| {
        !host.is_empty()
            && !host.ends_with('/')
            && host
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || ".-:[]".contains(character))
    })
}

fn read_key(entry: &Map<String, Value>, index: usize) -> Result<(Digest32, Key), String> {
    let at = format!("keys[{index}]");
    const FIELDS: [&str; 9] = [
        "id",
        "hash",
        "kind",
        "operations",
        "allowedOrigins",
        "rateLimit",
        "maxConcurrent",
        "signVerificationCodes",
        "disabled",
    ];

    if let Some(field) = entry.keys().find(|field| !FIELDS.contains(&field.as_str())) {
        return Err(format!("{at}: unknown field \"{field}\""));
    }

    let id = entry
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= MAXIMUM_ID_LENGTH
                && id
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || "-_.".contains(character))
        })
        .ok_or_else(|| format!("{at}: id must be 1 to 64 letters, digits, '-', '_' or '.'"))?;

    let digest = entry
        .get("hash")
        .and_then(Value::as_str)
        .and_then(|hash| hash.strip_prefix(HASH_PREFIX))
        .and_then(parse_hex)
        .ok_or_else(|| format!("{at}: hash must be \"sha256:\" and 64 hex digits"))?;

    let kind = match entry.get("kind") {
        None => Kind::Secret,
        Some(value) if value.as_str() == Some("secret") => Kind::Secret,
        Some(value) if value.as_str() == Some("publishable") => Kind::Publishable,
        Some(_) => return Err(format!("{at}: kind must be \"secret\" or \"publishable\"")),
    };

    let operations = match strings(entry.get("operations"), &at, "operations")? {
        None => default_operations(kind),
        Some(names) => names
            .iter()
            .map(|name| {
                operation_from_name(name)
                    .ok_or_else(|| format!("{at}: unknown operation \"{name}\""))
            })
            .collect::<Result<Vec<_>, _>>()?,
    };

    if kind == Kind::Publishable && operations.contains(&Operation::Sign) {
        return Err(format!("{at}: a publishable key cannot sign"));
    }
    if kind == Kind::Publishable && operations.contains(&Operation::TemplateRender) {
        return Err(format!("{at}: a publishable key cannot render stored templates"));
    }

    if kind == Kind::Publishable && operations.contains(&Operation::Signing) {
        return Err(format!("{at}: a publishable key cannot sign envelopes"));
    }

    let sign_verification_codes = match entry.get("signVerificationCodes") {
        None => kind == Kind::Secret,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| format!("{at}: signVerificationCodes must be true or false"))?,
    };

    if kind == Kind::Publishable && sign_verification_codes {
        return Err(format!("{at}: a publishable key cannot sign verification codes"));
    }

    let allowed_origins =
        strings(entry.get("allowedOrigins"), &at, "allowedOrigins")?.unwrap_or_default();

    if let Some(origin) = allowed_origins.iter().find(|origin| !valid_origin(origin)) {
        return Err(format!("{at}: \"{origin}\" is not an origin like https://app.example.com"));
    }

    if kind == Kind::Publishable && allowed_origins.is_empty() {
        return Err(format!("{at}: a publishable key needs allowedOrigins"));
    }

    let rate_limit = read_rate_limit(entry.get("rateLimit"), &at)?;
    let maximum_concurrent = match entry.get("maxConcurrent") {
        None => None,
        Some(value) => Some(
            value
                .as_u64()
                .filter(|count| (1..=8192).contains(count))
                .ok_or_else(|| format!("{at}: maxConcurrent must be 1 to 8192"))?
                as usize,
        ),
    };

    Ok((
        digest,
        Key {
            cache_scope: digest,
            id: id.to_owned(),
            kind,
            operations,
            allowed_origins,
            rate_limit,
            maximum_concurrent,
            sign_verification_codes,
            rate_scope: None,
            tenant: None,
        },
    ))
}

impl KeyRing {
    pub fn allows_origin(&self, origin: &str) -> bool {
        self.keys.values().any(|key| key.allows_origin(origin))
    }

    /// One secret key allowed every operation, as `PRESSJET_API_KEY` configures it. The operator
    /// who sets it is the one who configures signing on the same server, so it may sign, and its
    /// verification codes are signed for its own key scope.
    pub fn single(secret: &str, rate_limit: Option<RateLimit>) -> KeyRing {
        let key = Key {
            cache_scope: digest(secret),
            id: "default".into(),
            kind: Kind::Secret,
            operations: Operation::ALL.to_vec(),
            allowed_origins: Vec::new(),
            rate_limit,
            maximum_concurrent: None,
            sign_verification_codes: true,
            rate_scope: None,
            tenant: None,
        };

        KeyRing { keys: HashMap::from([(digest(secret), Arc::new(key))]), require_prefix: false }
    }

    pub fn parse(text: &str) -> Result<KeyRing, String> {
        let root: Value =
            serde_json::from_str(text).map_err(|error| format!("not valid JSON ({error})"))?;
        let entries = root
            .get("keys")
            .and_then(Value::as_array)
            .ok_or("the file must be an object with a \"keys\" list")?;
        let mut keys = HashMap::new();
        let mut digests = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();

        for (index, entry) in entries.iter().enumerate() {
            let entry =
                entry.as_object().ok_or_else(|| format!("keys[{index}] must be an object"))?;

            if entry.get("disabled").is_some_and(|value| !value.is_boolean()) {
                return Err(format!("keys[{index}]: disabled must be true or false"));
            }

            let (digest, key) = read_key(entry, index)?;

            if !ids.insert(key.id.clone()) {
                return Err(format!("keys[{index}]: the id \"{}\" is used twice", key.id));
            }

            if !digests.insert(digest) {
                return Err(format!("keys[{index}]: the same key is listed twice"));
            }

            if entry.get("disabled").and_then(Value::as_bool) != Some(true) {
                keys.insert(digest, Arc::new(key));
            }
        }

        Ok(KeyRing { keys, require_prefix: true })
    }

    pub fn read(path: &Path) -> Result<KeyRing, String> {
        Self::changed(path, &mut None)?.ok_or_else(|| "Missing initial key ring".into())
    }

    /// Only a successfully parsed file advances the fingerprint.
    pub fn changed(
        path: &Path,
        previous: &mut Option<Digest32>,
    ) -> Result<Option<KeyRing>, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("Cannot read the key file {}: {error}", path.display()))?;
        let fingerprint = digest(&text);
        if previous.as_ref() == Some(&fingerprint) {
            return Ok(None);
        }
        let ring = Self::parse(&text)
            .map_err(|reason| format!("Invalid key file {}: {reason}", path.display()))?;
        *previous = Some(fingerprint);
        Ok(Some(ring))
    }

    pub fn find(&self, secret: &str) -> Option<Arc<Key>> {
        let key = self.keys.get(&digest(secret))?;
        let expected = match key.kind {
            Kind::Secret => SECRET_PREFIX,
            Kind::Publishable => PUBLISHABLE_PREFIX,
        };

        (!self.require_prefix || secret.starts_with(expected)).then(|| key.clone())
    }

    pub(crate) fn find_digest(&self, digest: &Digest32) -> Option<&Key> {
        self.keys.get(digest).map(Arc::as_ref)
    }

    fn find_digest_shared(&self, digest: &Digest32) -> Option<Arc<Key>> {
        self.keys.get(digest).cloned()
    }

    pub(crate) fn find_id(&self, id: &str) -> Option<&Key> {
        self.keys.values().find(|key| key.id == id).map(Arc::as_ref)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }
}

/// Where the server looks up the keys it accepts: a key file (or the one key), re-read when it
/// changes, or the tenancy database, cached for five seconds.
pub enum KeySource {
    File(std::sync::RwLock<Arc<KeyRing>>),
    Database(Arc<crate::tenancy::Tenancy>),
}

impl KeySource {
    pub fn file(ring: KeyRing) -> KeySource {
        KeySource::File(std::sync::RwLock::new(Arc::new(ring)))
    }

    /// Installs a re-read key file; the database needs no such call.
    pub fn replace(&self, ring: KeyRing) {
        if let KeySource::File(current) = self {
            *current.write().expect("key ring") = Arc::new(ring);
        }
    }

    /// The key whose secret this is. `Err` when the database cannot be asked.
    pub async fn find(&self, secret: &str) -> Result<Option<Arc<Key>>, crate::pool::Failure> {
        match self {
            KeySource::File(ring) => Ok(ring.read().expect("key ring").find(secret)),
            KeySource::Database(tenancy) => {
                if !well_formed_secret(secret) {
                    return Ok(None);
                }

                let Some(key) = tenancy.key(&digest(secret)).await? else { return Ok(None) };
                let expected = match key.kind {
                    Kind::Secret => SECRET_PREFIX,
                    Kind::Publishable => PUBLISHABLE_PREFIX,
                };

                Ok(secret.starts_with(expected).then_some(key))
            }
        }
    }

    /// The key a render ticket names as its issuer, by the digest of its secret.
    pub async fn find_digest(
        &self,
        digest: &Digest32,
    ) -> Result<Option<Arc<Key>>, crate::pool::Failure> {
        match self {
            KeySource::File(ring) => Ok(ring.read().expect("key ring").find_digest_shared(digest)),
            KeySource::Database(tenancy) => tenancy.key(digest).await,
        }
    }

    /// Whether a browser origin may be served at all. Keys of the database list their own
    /// origins, and the request is refused once its key is known not to allow it.
    pub fn allows_origin(&self, origin: &str) -> bool {
        match self {
            KeySource::File(ring) => ring.read().expect("key ring").allows_origin(origin),
            KeySource::Database(_) => true,
        }
    }

    /// How many keys share the server, for the fair shares of workers and memory. Keys of the
    /// database belong to many projects, so they always share.
    pub fn count(&self) -> usize {
        match self {
            KeySource::File(ring) => ring.read().expect("key ring").len(),
            KeySource::Database(_) => 2,
        }
    }
}

/// Whether `secret` has the shape of one `new_secret` makes: a known prefix and 32 random bytes in
/// unpadded URL-safe base64. A bearer string of any other shape cannot be a key of the database,
/// so it is refused before anything is looked up.
pub fn well_formed_secret(secret: &str) -> bool {
    secret
        .strip_prefix(SECRET_PREFIX)
        .or_else(|| secret.strip_prefix(PUBLISHABLE_PREFIX))
        .is_some_and(|random| {
            random.len() == 43
                && random.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        })
}

/// A new random secret of the given kind.
pub fn new_secret(kind: Kind) -> Result<String, String> {
    let mut random = [0u8; 32];

    getrandom::fill(&mut random).map_err(|_| "The system random source failed".to_string())?;

    let prefix = match kind {
        Kind::Secret => SECRET_PREFIX,
        Kind::Publishable => PUBLISHABLE_PREFIX,
    };

    Ok(format!("{prefix}{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random)))
}

/// A new random key and the line the key file needs for it.
pub fn generate(kind: Kind, id: &str) -> Result<(String, String), String> {
    let secret = new_secret(kind)?;
    let mut entry =
        serde_json::json!({ "id": id, "hash": format!("{HASH_PREFIX}{}", hex(&digest(&secret))) });

    if kind == Kind::Publishable {
        entry["kind"] = "publishable".into();
        entry["allowedOrigins"] = serde_json::json!(["https://app.example.com"]);
    }

    Ok((secret, entry.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_shape_of_a_generated_secret_is_well_formed() {
        for kind in [Kind::Secret, Kind::Publishable] {
            assert!(well_formed_secret(&new_secret(kind).expect("a secret")));
        }

        let good = new_secret(Kind::Secret).expect("a secret");

        for bad in [
            String::new(),
            "pj_sk_".into(),
            "Bearer".into(),
            good[..good.len() - 1].to_owned(),
            format!("{good}x"),
            good.replace("pj_sk_", "pj_xx_"),
            format!("{}=", &good[..good.len() - 1]),
            format!("{}+", &good[..good.len() - 1]),
            format!("{}é", &good[..good.len() - 2]),
            "x".repeat(10_000),
        ] {
            assert!(!well_formed_secret(&bad), "{bad:?}");
        }
    }

    fn file(entries: &str) -> Result<KeyRing, String> {
        KeyRing::parse(&format!("{{\"keys\":[{entries}]}}"))
    }

    #[test]
    fn finds_a_generated_key_by_its_secret_only() {
        let (secret, entry) = generate(Kind::Secret, "backend").expect("a key");
        let ring = file(&entry).expect("a ring");
        let key = ring.find(&secret).expect("the key");

        assert!(secret.starts_with(SECRET_PREFIX) && secret.len() > 40);
        assert_eq!(key.id, "backend");
        assert!(key.allows(Operation::Generate));
        assert!(ring.find(&format!("{secret}x")).is_none());
        assert!(!entry.contains(&secret));
    }

    #[test]
    fn a_default_secret_key_cannot_sign() {
        let (secret, entry) = generate(Kind::Secret, "backend").expect("a key");
        let key = file(&entry).expect("a ring").find(&secret).expect("the key");

        assert!(!key.allows(Operation::Sign) && !key.allows(Operation::Signing));
        assert!(
            Operation::ALL
                .into_iter()
                .filter(|operation| !matches!(operation, Operation::Sign | Operation::Signing))
                .all(|operation| key.allows(operation))
        );

        // Listing `sign` lets the key sign.
        let signer = entry.replace('}', ",\"operations\":[\"generate\",\"sign\"]}");
        let key = file(&signer).expect("a ring").find(&secret).expect("the key");

        assert!(key.allows(Operation::Sign) && !key.allows(Operation::Merge));

        // The single server secret keeps every operation.
        let single = KeyRing::single(&secret, None).find(&secret).expect("the key");

        assert!(Operation::ALL.into_iter().all(|operation| single.allows(operation)));
    }

    #[test]
    fn publishable_keys_are_limited_to_their_origins_and_operations() {
        let (secret, entry) = generate(Kind::Publishable, "web").expect("a key");
        let ring = file(&entry).expect("a ring");
        let key = ring.find(&secret).expect("the key");

        assert_eq!(key.kind, Kind::Publishable);
        assert!(key.allows(Operation::Generate) && !key.allows(Operation::Merge));
        assert!(key.allows_origin("https://app.example.com"));
        assert!(!key.allows_origin("https://evil.example.com"));
    }

    #[test]
    fn a_publishable_key_never_signs_verification_codes() {
        let (secret, entry) = generate(Kind::Secret, "backend").expect("a key");
        let (browser, browser_entry) = generate(Kind::Publishable, "web").expect("a key");
        let ring = file(&format!("{entry},{browser_entry}")).expect("a ring");
        let backend = ring.find(&secret).expect("the key");

        // A secret key signs for the start of its own digest; a publishable key gets no scope.
        assert_eq!(backend.verification_scope(), Some(verification_scope(&digest(&secret))));
        assert_eq!(ring.find(&browser).expect("the key").verification_scope(), None);
        assert_eq!(
            KeyRing::single(&secret, None).find(&secret).expect("the key").verification_scope(),
            backend.verification_scope()
        );

        // A secret key may opt out; a publishable key may not opt in.
        let unsigned = entry.replace('}', ",\"signVerificationCodes\":false}");

        assert_eq!(
            file(&unsigned).expect("a ring").find(&secret).expect("the key").verification_scope(),
            None
        );
        assert!(file(&browser_entry.replace('}', ",\"signVerificationCodes\":true}")).is_err());
        assert!(file(&entry.replace('}', ",\"signVerificationCodes\":\"yes\"}")).is_err());
        assert!(file(&browser_entry.replace('}', ",\"signVerificationCodes\":false}")).is_ok());
    }

    #[test]
    fn rotating_a_credential_changes_its_cache_scope() {
        let (first, entry) = generate(Kind::Secret, "tenant").unwrap();
        let (second, replacement) = generate(Kind::Secret, "tenant").unwrap();
        let before = file(&entry).unwrap().find(&first).unwrap();
        let after = file(&replacement).unwrap().find(&second).unwrap();
        assert_ne!(before.cache_scope, after.cache_scope);
    }

    #[test]
    fn a_secret_with_the_wrong_prefix_is_refused() {
        let secret = format!("{PUBLISHABLE_PREFIX}abc");
        let entry = format!("{{\"id\":\"a\",\"hash\":\"sha256:{}\"}}", hex(&digest(&secret)));

        assert!(file(&entry).expect("a ring").find(&secret).is_none());
    }

    #[test]
    fn publishable_keys_cannot_sign_envelopes() {
        let hash = format!("sha256:{}", "ab".repeat(32));
        let entry = format!(
            "{{\"id\":\"a\",\"hash\":\"{hash}\",\"kind\":\"publishable\",\"allowedOrigins\":[\"https://a.com\"],\"operations\":[\"signing\"]}}"
        );
        assert!(file(&entry).err().expect("refused").contains("cannot"));
        // A secret key signs envelopes only when its entry lists `signing`.
        let (secret, entry) = generate(Kind::Secret, "backend").unwrap();
        assert!(!file(&entry).unwrap().find(&secret).unwrap().allows(Operation::Signing));
        let listed = entry.replace('}', ",\"operations\":[\"signing\"]}");
        assert!(file(&listed).unwrap().find(&secret).unwrap().allows(Operation::Signing));
        let (secret, entry) = generate(Kind::Publishable, "web").unwrap();
        assert!(!file(&entry).unwrap().find(&secret).unwrap().allows(Operation::Signing));
    }

    #[test]
    fn refuses_unclear_key_files() {
        let hash = format!("sha256:{}", "ab".repeat(32));
        let refused = |entry: String| file(&entry).is_err();

        assert!(refused(format!("{{\"id\":\"a\",\"hash\":\"{hash}\",\"extra\":1}}")));
        assert!(refused("{\"id\":\"a\",\"hash\":\"md5:00\"}".into()));
        assert!(refused(format!("{{\"id\":\"a b\",\"hash\":\"{hash}\"}}")));
        assert!(refused(format!(
            "{{\"id\":\"a\",\"hash\":\"{hash}\",\"operations\":[\"print\"]}}"
        )));
        assert!(refused(format!("{{\"id\":\"a\",\"hash\":\"{hash}\",\"kind\":\"publishable\"}}")));
        assert!(refused(format!(
            "{{\"id\":\"a\",\"hash\":\"{hash}\",\"kind\":\"publishable\",\"allowedOrigins\":[\"https://a.com/\"]}}"
        )));
        assert!(refused(format!(
            "{{\"id\":\"a\",\"hash\":\"{hash}\",\"rateLimit\":{{\"perMinute\":0}}}}"
        )));
        assert!(refused(format!(
            "{{\"id\":\"a\",\"hash\":\"{hash}\"}},{{\"id\":\"a\",\"hash\":\"sha256:{}\"}}",
            "cd".repeat(32)
        )));
        assert!(KeyRing::parse("[]").is_err());
    }

    #[test]
    fn key_kind_and_disabled_duplicates_are_checked() {
        let (_, entry) = generate(Kind::Secret, "first").unwrap();
        assert!(file(&entry.replace('}', ",\"kind\":null}")).is_err());
        let disabled = entry.replace('}', ",\"disabled\":true}");
        let other = entry.replace("first", "second");
        assert!(file(&format!("{disabled},{other}")).is_err());
        assert!(file(&format!("{other},{disabled}")).is_err());
    }

    #[test]
    fn key_reload_tracks_only_successful_reads() {
        let path =
            std::env::temp_dir().join(format!("pressjet-reload-{}.json", std::process::id()));
        let (_, entry) = generate(Kind::Secret, "first").unwrap();
        std::fs::write(&path, format!(r#"{{"keys":[{entry}]}}"#)).unwrap();
        let mut last = None;
        assert_eq!(KeyRing::changed(&path, &mut last).unwrap().unwrap().len(), 1);
        let valid = last;
        std::fs::write(&path, "[").unwrap();
        assert!(KeyRing::changed(&path, &mut last).is_err());
        assert_eq!(last, valid);
        std::fs::write(&path, r#"{"keys":[]}"#).unwrap();
        assert_eq!(KeyRing::changed(&path, &mut last).unwrap().unwrap().len(), 0);
        assert!(KeyRing::changed(&path, &mut last).unwrap().is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn disabled_keys_stay_valid_but_do_not_authenticate() {
        let (secret, entry) = generate(Kind::Secret, "old").expect("a key");
        let disabled = entry.replace('}', ",\"disabled\":true}");
        let ring = file(&disabled).expect("a ring");

        assert!(ring.find(&secret).is_none());
        assert_eq!(ring.len(), 0);
    }
}
