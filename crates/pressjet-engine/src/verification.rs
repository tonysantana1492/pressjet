//! Verification codes: a code on every page that names the document, carries a digest of the
//! source it was rendered from and the page it is on, and, when the deployment holds a key, an
//! Ed25519 signature of that identity, so a printed or scanned copy can be traced to its original
//! and checked offline.
//!
//! A signed code also names the key scope it was issued for: the first 8 bytes (16 hex digits) of
//! the SHA-256 of the API key that asked for the document. The signature covers the scope, so a
//! verifier that knows which key issues its documents can tell them from codes issued to anyone
//! else on the same deployment.
//!
//! The digest covers the source document, not the PDF: the code is part of the PDF, so the PDF
//! cannot contain its own digest. Keep the source (or its digest) with the record of the
//! document, and a copy proves which version it is.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::OnceLock;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Signer as _, SigningKey, Verifier as _, VerifyingKey};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

const VERSION: &str = "PJV1";
const POSITIONS: [&str; 7] = [
    "bottom-right",
    "bottom-left",
    "bottom-center",
    "top-right",
    "top-left",
    "left-edge",
    "right-edge",
];
const KEYS: [&str; 7] = ["id", "url", "format", "position", "size", "caption", "inset"];

static KEY: OnceLock<SigningKey> = OnceLock::new();

/// The key scope of codes signed outside [`with_verification_scope`]: renders in this process
/// that no API key asked for, such as the command line, the SDK, or a server with authentication
/// disabled.
pub const ANONYMOUS_KEY_SCOPE: [u8; 8] = [0; 8];

thread_local! {
    /// Whom the codes stamped on this thread are signed for: a key scope, or `None` to stamp them
    /// unsigned.
    static SCOPE: Cell<Option<[u8; 8]>> = const { Cell::new(Some(ANONYMOUS_KEY_SCOPE)) };
}

/// Runs `render` with the verification codes it stamps signed for `scope`, the first 8 bytes of
/// the SHA-256 of the caller's API key, or left unsigned when `scope` is `None` (a caller that may
/// not obtain signed codes). Renders outside this call sign for [`ANONYMOUS_KEY_SCOPE`]. Without
/// an installed key, codes are unsigned either way.
pub fn with_verification_scope<T>(scope: Option<[u8; 8]>, render: impl FnOnce() -> T) -> T {
    struct Restore(Option<[u8; 8]>);

    impl Drop for Restore {
        fn drop(&mut self) {
            SCOPE.with(|scope| scope.set(self.0));
        }
    }

    let _restore = Restore(SCOPE.with(|current| current.replace(scope)));

    render()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A verification id: 1 to 64 letters, digits or `- _ . :` and `/`. Only such ids are ever stamped,
/// so a code naming any other id was not issued.
fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:/".contains(c))
}

/// A digest as [`digest`] writes it: 22 base64url characters.
fn valid_digest(digest: &str) -> bool {
    digest.len() == 22 && digest.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// A key scope as a code carries it: exactly 16 lowercase hex digits.
fn valid_scope(scope: &str) -> bool {
    scope.len() == 16 && scope.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Installs the deployment's verification key, a 32-byte Ed25519 seed, for every later render in
/// this process, and returns its public key (base64url). Only the first call installs.
pub fn install_verification_key(seed: &[u8]) -> Result<String, String> {
    let seed: [u8; 32] =
        seed.try_into().map_err(|_| "a verification key is a 32-byte Ed25519 seed")?;
    let key = SigningKey::from_bytes(&seed);
    let public = URL_SAFE_NO_PAD.encode(key.verifying_key().to_bytes());

    KEY.set(key).map_err(|_| "a verification key is already installed")?;

    Ok(public)
}

/// The installed key's public half (base64url), which verifiers need.
pub fn verification_public_key() -> Option<String> {
    KEY.get().map(|key| URL_SAFE_NO_PAD.encode(key.verifying_key().to_bytes()))
}

/// Signs a message with the installed key, as base64url; `None` without a key.
pub(crate) fn sign(message: &str) -> Option<String> {
    KEY.get().map(|key| URL_SAFE_NO_PAD.encode(key.sign(message.as_bytes()).to_bytes()))
}

/// JSON with object keys sorted and no whitespace, so the same document always has the same
/// digest however its keys were ordered.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();

            keys.sort();
            out.push('{');

            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }

                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                canonical(&map[key], out);
            }

            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');

            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }

                canonical(item, out);
            }

            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The digest of a document: SHA-256 of its canonical JSON without its `verification` property,
/// first 16 bytes, base64url (22 characters).
pub fn digest(layout: &Value) -> String {
    let mut document = layout.clone();

    if let Some(properties) = document.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove("verification");
    }

    let mut text = String::new();

    canonical(&document, &mut text);

    URL_SAFE_NO_PAD.encode(&Sha256::digest(text.as_bytes())[..16])
}

fn settings(layout: Option<&Value>) -> Option<&Map<String, Value>> {
    layout?.get("properties")?.get("verification")?.as_object()
}

thread_local! {
    /// What the codes of the document being rendered on this thread sign, without the page
    /// count: version, document id and the digest of the source as the caller sent it.
    static IDENTITY: RefCell<Option<Rc<str>>> = const { RefCell::new(None) };
}

pub(crate) fn current_identity() -> Option<Rc<str>> {
    IDENTITY.with(|identity| identity.borrow().clone())
}

/// Why a `verification` property is refused, with the key it names.
pub(crate) fn problem(value: &Value) -> Option<(&'static str, String)> {
    let Some(settings) = value.as_object() else {
        return Some(("", "verification is an object".into()));
    };

    if let Some(key) = settings.keys().find(|key| !KEYS.contains(&key.as_str())) {
        let short: String = key.chars().take(40).collect();

        return Some(("", format!("unknown verification key \"{short}\"")));
    }

    let id = settings.get("id").and_then(Value::as_str).unwrap_or_default();

    if !valid_id(id) {
        return Some(("/id", "a verification id is 1 to 64 letters, digits or - _ . : /".into()));
    }

    let text = |key: &str| settings.get(key).map(Value::as_str);

    if let Some(url) = text("url")
        && !url.is_some_and(|url| {
            url.starts_with("https://") && url.len() <= 200 && !url.chars().any(char::is_whitespace)
        })
    {
        return Some((
            "/url",
            "a verification url is an https:// address of at most 200 characters".into(),
        ));
    }

    if text("format").is_some_and(|format| !matches!(format, Some("qr" | "pdf417" | "datamatrix")))
    {
        return Some(("/format", "the verification format is qr, pdf417 or datamatrix".into()));
    }

    if text("position")
        .is_some_and(|position| !position.is_some_and(|position| POSITIONS.contains(&position)))
    {
        return Some((
            "/position",
            format!("the verification position is one of {}", POSITIONS.join(", ")),
        ));
    }

    for (key, range) in [("size", 18.0..=144.0), ("inset", 0.0..=144.0)] {
        if settings
            .get(key)
            .is_some_and(|value| !value.as_f64().is_some_and(|value| range.contains(&value)))
        {
            return Some((
                "",
                format!(
                    "verification {key} is a number of points from {} to {}",
                    range.start(),
                    range.end()
                ),
            ));
        }
    }

    if settings.get("caption").is_some_and(|caption| !caption.is_boolean()) {
        return Some(("/caption", "caption is true or false".into()));
    }

    None
}

fn node(kind: &str, properties: Value, children: Vec<Value>) -> Value {
    json!({ "type": kind, "properties": properties, "children": children })
}

/// The document with its verification code added to every page, or `None` when it asks for
/// none. The code is a repeated, absolutely placed node, so it lands on every page a page node
/// flows onto, and its value is filled in with the page numbers when the pages are known.
pub(crate) fn stamp(layout: Option<&Value>) -> Option<Value> {
    IDENTITY.with(|identity| identity.replace(None));

    let settings = settings(layout)?;
    stamp_requested(layout?, settings)
}

// Reset the per-document identity above even when this document has no stamp.
#[cfg_attr(target_family = "wasm", inline(never))]
fn stamp_requested(layout: &Value, settings: &Map<String, Value>) -> Option<Value> {
    if layout.pointer("/properties/verification").and_then(problem).is_some() {
        return None;
    }
    let id = settings.get("id")?.as_str()?;
    let format = settings.get("format").and_then(Value::as_str).unwrap_or("qr");
    let position = settings.get("position").and_then(Value::as_str).unwrap_or("bottom-right");
    let size = settings.get("size").and_then(Value::as_f64);
    let inset = settings.get("inset").and_then(Value::as_f64);
    let caption = settings.get("caption").and_then(Value::as_bool).unwrap_or(true);
    let digest = digest(layout);
    // Signed only with an installed key, and only for a caller allowed signed codes.
    let scope = KEY.get().and(SCOPE.with(Cell::get)).map(|scope| hex(&scope));

    if let Some(scope) = &scope {
        IDENTITY.with(|identity| {
            identity.replace(Some(Rc::from(format!("{VERSION}|{scope}|{id}|{digest}"))))
        });
    }
    let value = match settings.get("url").and_then(Value::as_str) {
        Some(url) => {
            let (base, with_id) = if url.contains("{id}") {
                (url.replace("{id}", id), true)
            } else {
                (url.to_owned(), false)
            };
            let joiner = if base.contains('?') { '&' } else { '?' };
            let id_part = if with_id { String::new() } else { format!("id={id}&") };
            let signature_part = scope
                .as_ref()
                .map_or_else(String::new, |scope| format!("&k={scope}&s={{signature}}"));

            format!(
                "{base}{joiner}{id_part}v=1&d={digest}&p={{pageNumber}}/{{totalPages}}{signature_part}"
            )
        }
        None => {
            let signature_part =
                scope.as_ref().map_or_else(String::new, |scope| format!(":{scope}:{{signature}}"));

            format!("{VERSION}:{id}:{digest}:{{pageNumber}}/{{totalPages}}{signature_part}")
        }
    };
    let mut stamped = layout.clone();

    if let Some(pages) = stamped.get_mut("children").and_then(Value::as_array_mut) {
        for page in pages {
            let margins = margins(page);
            let mark = page_stamp(id, format, &value, position, size, inset, caption, margins);

            if let Some(children) = page.get_mut("children").and_then(Value::as_array_mut) {
                children.push(mark);
            }
        }
    }

    Some(stamped)
}

/// The padding of a page node (top, right, bottom, left) in points: its margins.
fn margins(page: &Value) -> [f32; 4] {
    use crate::layout::style::{Container, Length, Style};

    let size = page.pointer("/properties/size").and_then(Value::as_str);
    let (width, height) = crate::layout::tree::page_size(size).unwrap_or((612.0, 792.0));
    let style = page.pointer("/properties/style").and_then(Value::as_object);
    let resolved = Style::resolve(style, Container { width, height }).unwrap_or_default();

    resolved.padding.map(|side| match side {
        Length::Points(points) => points,
        Length::Fraction(fraction) => fraction * width,
        Length::Auto => 0.0,
    })
}

/// The code (and its caption) for one page, inside the margin its position names, so it never
/// covers the content. A margin too narrow for the asked size makes the code smaller; the layout
/// report then warns when it is too small to scan.
#[allow(clippy::too_many_arguments)]
fn page_stamp(
    id: &str,
    format: &str,
    value: &str,
    position: &str,
    size: Option<f64>,
    inset: Option<f64>,
    caption: bool,
    margins: [f32; 4],
) -> Value {
    const GAP: f64 = 6.0;

    let edge = position.ends_with("edge");
    let margin = f64::from(match position {
        "left-edge" => margins[3],
        "right-edge" => margins[1],
        _ if position.starts_with("top") => margins[0],
        _ => margins[2],
    });
    // The code's short side fills the margin, less a gap on each side, up to 72 points.
    let short = size.unwrap_or(72.0).min((margin - 2.0 * GAP).max(12.0));
    let inset = inset.unwrap_or((margin - short) / 2.0).max(0.0);
    let (code_width, code_height) =
        if format == "pdf417" { (short * 3.5, short) } else { (short, short) };
    let mut properties = json!({ "format": format, "value": value, "alt": format!("Verification code of {id}"),
                                 "style": { "width": code_width, "height": code_height } });

    // The lowest correction keeps the modules large; the code is reprinted on every page.
    match format {
        "qr" => properties["errorCorrection"] = json!("L"),
        "pdf417" => properties["errorCorrection"] = json!(2),
        _ => {}
    }

    let mut children = vec![node("barcode", properties, Vec::new())];

    if caption {
        children.push(node(
            "text",
            json!({ "pageNumberText": format!("{id} · {{pageNumber}}/{{totalPages}}"),
                    "style": { "fontFamily": "Helvetica", "fontSize": 6, "color": "#555555", "fontWeight": 400,
                               "fontStyle": "normal", "lineHeight": 1.2, "maxWidth": 120 } }),
            Vec::new(),
        ));
    }

    let length = code_width + if caption { 126.0 } else { 0.0 };
    let mut style = Map::new();

    style.insert("position".into(), json!("absolute"));
    style.insert("alignItems".into(), json!("center"));
    style.insert("gap".into(), json!(GAP));

    if edge {
        style.insert("flexDirection".into(), json!("row"));
        style.insert("width".into(), json!(length));
        style.insert("height".into(), json!(code_height));
        style.insert("top".into(), json!("50%"));
        style.insert("transformOrigin".into(), json!("0 0"));

        if position == "left-edge" {
            // Turned a quarter left about its top left corner, the strip reads bottom to top.
            style.insert("left".into(), json!(inset));
            style.insert(
                "transform".into(),
                json!(format!("translateY({}) rotate(-90deg)", length / 2.0)),
            );
        } else {
            style.insert("left".into(), json!("100%"));
            style.insert(
                "transform".into(),
                json!(format!("translate({}, {}) rotate(90deg)", -inset, -length / 2.0)),
            );
        }
    } else {
        let (vertical, horizontal) = position.split_once('-').unwrap_or(("bottom", "right"));

        style.insert(vertical.into(), json!(inset));
        style.insert(
            "flexDirection".into(),
            json!(if horizontal == "right" { "row-reverse" } else { "row" }),
        );

        if horizontal == "center" {
            style.insert("left".into(), json!(0));
            style.insert("right".into(), json!(0));
            style.insert("justifyContent".into(), json!("center"));
        } else {
            // Level with the content's edge.
            let side = f64::from(if horizontal == "left" { margins[3] } else { margins[1] });

            style.insert(horizontal.into(), json!(side));
        }
    }

    node("view", json!({ "fixed": true, "role": "artifact", "style": style }), children)
}

/// What a scanned verification code says, and whether it holds. `public_key` (base64url)
/// checks the signature, defaulting to the installed key; `document` is the source to compare
/// the digest with.
pub fn verify(code: &str, public_key: Option<&str>, document: Option<&Value>) -> Value {
    verify_with_key_scope(code, public_key, document, None)
}

/// As [`verify`], and with `key_scope` (16 hex digits) the code must also have been issued for
/// that key scope, so a verifier accepts only the codes of the key that issues its documents.
pub fn verify_with_key_scope(
    code: &str,
    public_key: Option<&str>,
    document: Option<&Value>,
    key_scope: Option<&str>,
) -> Value {
    let key = public_key
        .and_then(|key| URL_SAFE_NO_PAD.decode(key.trim()).ok())
        .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok())
        .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        .or_else(|| KEY.get().map(SigningKey::verifying_key));

    check(code, key, document, key_scope)
}

/// The answer of [`verify_with_key_scope`] once the public key, if any, is known.
fn check(
    code: &str,
    key: Option<VerifyingKey>,
    document: Option<&Value>,
    key_scope: Option<&str>,
) -> Value {
    let Some(Code { id, digest, page, total, scope, signature }) = parse(code.trim()) else {
        return json!({ "valid": false, "reason": "not a Pressjet verification code" });
    };
    let signed = match (&signature, key) {
        (Some(signature), Some(key)) => {
            // Codes from before key scopes sign the identity without one; they keep verifying.
            let message = match &scope {
                Some(scope) => format!("{VERSION}|{scope}|{id}|{digest}|{total}"),
                None => format!("{VERSION}|{id}|{digest}|{total}"),
            };
            let valid = URL_SAFE_NO_PAD
                .decode(signature)
                .ok()
                .and_then(|bytes| <[u8; 64]>::try_from(bytes.as_slice()).ok())
                .is_some_and(|bytes| {
                    key.verify(message.as_bytes(), &Signature::from_bytes(&bytes)).is_ok()
                });

            Some(valid)
        }
        _ => None,
    };
    let matches = document.map(|document| self::digest(document) == digest);
    let scope_matches = key_scope.map(|expected| {
        scope.as_deref().is_some_and(|scope| scope.eq_ignore_ascii_case(expected.trim()))
    });
    // With a key to check against, a code without a signature proves nothing about its issuer.
    let reason = if page < 1 || page > total {
        Some("page")
    } else if signature.is_none() && key.is_some() {
        Some("unsigned")
    } else if signed == Some(false) {
        Some("signature")
    } else if scope_matches == Some(false) {
        Some("scope")
    } else if key_scope.is_some() && signed.is_none() {
        // A scope that no key checked could have been written by anyone.
        Some("unchecked")
    } else if matches == Some(false) {
        Some("document")
    } else {
        None
    };
    let mut answer = json!({
        "valid": reason.is_none(),
        "id": id,
        "digest": digest,
        "page": page,
        "totalPages": total,
        "signature": match signed { Some(true) => "valid", Some(false) => "invalid", None if signature.is_some() => "unchecked", None => "absent" },
    });

    if let Some(reason) = reason {
        answer["reason"] = json!(reason);
    }

    if let Some(scope) = &scope {
        answer["keyScope"] = json!(scope);
    } else if signature.is_some() {
        answer["legacy"] = json!(true);
    }

    if let Some(matches) = matches {
        answer["documentMatches"] = json!(matches);
    }

    answer
}

/// What a code carries.
struct Code {
    id: String,
    digest: String,
    page: u32,
    total: u32,
    /// The key scope a signed code was issued for; `None` in unsigned codes and in codes signed
    /// before key scopes.
    scope: Option<String>,
    signature: Option<String>,
}

/// The fields of a code, in either form.
fn parse(code: &str) -> Option<Code> {
    let pages = |text: &str| -> Option<(u32, u32)> {
        let (page, total) = text.split_once('/')?;

        Some((page.parse().ok()?, total.parse().ok()?))
    };
    let read_scope = |scope: Option<&str>| -> Option<Option<String>> {
        match scope {
            None => Some(None),
            Some(scope) => valid_scope(scope).then(|| Some(scope.to_owned())),
        }
    };

    if let Some(rest) = code.strip_prefix(&format!("{VERSION}:")) {
        let parts: Vec<&str> = rest.split(':').collect();
        let (page, total) = pages(parts.get(2)?)?;
        // `id:digest:pages`, then `signature` (before key scopes) or `scope:signature`.
        let (scope, signature) = match parts.len() {
            3 => (None, None),
            4 => (None, Some(parts[3])),
            5 => (Some(parts[3]), Some(parts[4])),
            _ => return None,
        };

        return issued(Code {
            id: parts[0].to_owned(),
            digest: parts[1].to_owned(),
            page,
            total,
            scope: read_scope(scope)?,
            signature: signature.map(str::to_owned),
        });
    }

    let (address, query) = code.split_once('?')?;
    let field = |name: &str| {
        query.split('&').find_map(|pair| {
            pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value.to_owned())
        })
    };
    let named = field("id");
    let from_path = named.is_none();
    let id = named.or_else(|| address.rsplit('/').next().map(str::to_owned))?;
    let (page, total) = pages(&field("p")?)?;

    (field("v").as_deref() == Some("1")).then_some(())?;

    let code = Code {
        id,
        digest: field("d")?,
        page,
        total,
        scope: read_scope(field("k").as_deref())?,
        signature: field("s"),
    };

    // A url whose `{id}` is not its last path segment leaves some other segment there. Nothing is
    // signed in an unsigned code, so that segment is read as it is, within bounds.
    if from_path && code.signature.is_none() {
        let segment = code.id.chars().count() <= 200 && !code.id.chars().any(char::is_control);

        return (segment && valid_digest(&code.digest)).then_some(code);
    }

    issued(code)
}

/// The code when its id and digest have the shapes a stamp writes, so the message its signature
/// is checked against is always the one a stamp signed.
fn issued(code: Code) -> Option<Code> {
    (valid_id(&code.id) && valid_digest(&code.digest)).then_some(code)
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::SigningKey;
    use serde_json::json;

    use super::{check, digest, parse, stamp, verify};

    /// Signed with the seed of 32 bytes of 7, the key every test in this crate installs, before
    /// codes named a key scope: the signature covers `PJV1|id|digest|pages`.
    const LEGACY_DIGEST: &str = "v47Egz5RnazMXQBn35afvA";
    const LEGACY_SIGNATURE: &str =
        "dnOKCdUI8cRuSNxG7UPWS7YCmX3-bjJdWhmbpiCPcJo4iO7FhclvGWuVwcmDzQpVFAIef3Qrtf-jMtAe3vndBg";

    fn document() -> serde_json::Value {
        json!({ "type": "document", "properties": { "title": "Lease", "verification": { "id": "OH-2026-0417" } },
                "children": [{ "type": "page", "properties": {}, "children": [] }] })
    }

    fn key() -> ed25519_dalek::VerifyingKey {
        SigningKey::from_bytes(&[7; 32]).verifying_key()
    }

    #[test]
    fn the_digest_ignores_key_order_and_the_verification_itself() {
        let reordered = json!({ "children": [{ "children": [], "properties": {}, "type": "page" }],
                                "properties": { "title": "Lease" }, "type": "document" });

        assert_eq!(digest(&document()), digest(&reordered));
        assert_eq!(digest(&document()).len(), 22);
    }

    #[test]
    fn every_page_gets_a_code_with_the_page_numbers_to_fill_in() {
        let stamped = stamp(Some(&document())).expect("a stamped document");
        let code = &stamped["children"][0]["children"][0];

        assert_eq!(code["properties"]["fixed"], json!(true));
        assert!(
            code["children"][0]["properties"]["value"]
                .as_str()
                .expect("a value")
                .contains("{pageNumber}/{totalPages}")
        );
    }

    #[test]
    fn both_forms_parse_and_a_wrong_digest_does_not_match() {
        const D: &str = "abcdefghijklmnopqrstuv";
        let plain = parse(&format!("PJV1:OH-1:{D}:3/19")).expect("a code");
        let url = parse(&format!("https://verify.example/v/OH-1?v=1&d={D}&p=3/19&s=xyz"))
            .expect("a code");
        let scoped = parse(&format!("PJV1:OH-1:{D}:3/19:0123456789abcdef:xyz")).expect("a code");

        assert_eq!(
            (plain.id.as_str(), plain.page, plain.total, plain.signature),
            ("OH-1", 3, 19, None)
        );
        assert_eq!((url.id.as_str(), url.signature.as_deref()), ("OH-1", Some("xyz")));
        assert_eq!(
            (scoped.scope.as_deref(), scoped.signature.as_deref()),
            (Some("0123456789abcdef"), Some("xyz"))
        );
        assert!(parse(&format!("PJV1:OH-1:{D}:3/19:not-a-scope:xyz")).is_none());
        assert!(
            parse(&format!("https://verify.example/v/OH-1?v=1&d={D}&p=3/19&k=XYZ&s=xyz")).is_none()
        );
        // Only the id and digest shapes a stamp writes are codes.
        assert!(parse("PJV1:OH-1:abc:3/19").is_none());
        assert!(parse(&format!("PJV1:OH 1:{D}:3/19")).is_none());
        assert!(parse(&format!("PJV1:{}:{D}:3/19", "A".repeat(65))).is_none());
        assert_eq!(
            verify(&format!("PJV1:OH-1:{D}:3/19"), None, Some(&document()))["documentMatches"],
            json!(false)
        );
        assert_eq!(verify(&format!("PJV1:OH-1:{D}:20/19"), None, None)["valid"], json!(false));
        assert_eq!(verify("hello", None, None)["valid"], json!(false));
    }

    #[test]
    fn unsigned_codes_need_a_key_to_be_refused() {
        let code = format!("PJV1:OH-2026-0417:{}:1/1", digest(&document()));
        let without = check(&code, None, Some(&document()), None);
        let with = check(&code, Some(key()), Some(&document()), None);

        assert_eq!(
            (without["valid"].clone(), without["signature"].clone(), without.get("reason")),
            (json!(true), json!("absent"), None)
        );
        assert_eq!(
            (with["valid"].clone(), with["signature"].clone(), with["reason"].clone()),
            (json!(false), json!("absent"), json!("unsigned"))
        );
    }

    #[test]
    fn a_scoped_code_cannot_be_presented_as_a_code_from_before_key_scopes() {
        use base64::Engine as _;
        use ed25519_dalek::Signer as _;

        let scope = "0123456789abcdef";
        let message = format!("PJV1|{scope}|OH-2026-0417|{LEGACY_DIGEST}|1");
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(SigningKey::from_bytes(&[7; 32]).sign(message.as_bytes()).to_bytes());
        let issued = format!("PJV1:OH-2026-0417:{LEGACY_DIGEST}:1/1:{scope}:{signature}");

        assert_eq!(check(&issued, Some(key()), None, None)["valid"], json!(true));

        // Each of these asks for the same signed text without a scope field.
        for code in [
            format!("PJV1:{scope}|OH-2026-0417:{LEGACY_DIGEST}:1/1:{signature}"),
            format!("PJV1:{scope}:OH-2026-0417|{LEGACY_DIGEST}:1/1:{signature}"),
            format!(
                "https://verify.example.com/check?id={scope}|OH-2026-0417&v=1&d={LEGACY_DIGEST}&p=1/1&s={signature}"
            ),
            format!(
                "https://verify.example.com/check?id={scope}&v=1&d=OH-2026-0417|{LEGACY_DIGEST}&p=1/1&s={signature}"
            ),
        ] {
            let answer = check(&code, Some(key()), None, None);

            assert_eq!(answer["valid"], json!(false), "{code}: {answer}");
            assert_eq!(answer.get("legacy"), None, "{code}: {answer}");
        }
    }

    #[test]
    fn a_key_scope_no_key_checked_is_not_accepted() {
        let scope = "0123456789abcdef";
        let code = format!("PJV1:OH-2026-0417:{LEGACY_DIGEST}:1/1:{scope}:{LEGACY_SIGNATURE}");
        let unchecked = check(&code, None, None, Some(scope));
        let plain = check(&code, None, None, None);

        assert_eq!(
            (
                unchecked["valid"].clone(),
                unchecked["signature"].clone(),
                unchecked["reason"].clone()
            ),
            (json!(false), json!("unchecked"), json!("unchecked"))
        );
        // Without a scope asked for, an unchecked code keeps its earlier answer.
        assert_eq!((plain["valid"].clone(), plain.get("reason")), (json!(true), None));
    }

    #[test]
    fn codes_signed_before_key_scopes_keep_verifying() {
        let url = format!(
            "https://verify.example.com/check?id=OH-2026-0417&v=1&d={LEGACY_DIGEST}&p=1/1&s={LEGACY_SIGNATURE}"
        );

        assert_eq!(digest(&document()), LEGACY_DIGEST);

        for code in [format!("PJV1:OH-2026-0417:{LEGACY_DIGEST}:1/1:{LEGACY_SIGNATURE}"), url] {
            let answer = check(&code, Some(key()), Some(&document()), None);

            assert_eq!(
                (answer["valid"].clone(), answer["signature"].clone(), answer["legacy"].clone()),
                (json!(true), json!("valid"), json!(true)),
                "{answer}"
            );
            assert_eq!(answer.get("keyScope"), None);

            // A verifier that asks for a key scope cannot get it from a code that names none.
            let scoped = check(&code, Some(key()), None, Some("0123456789abcdef"));

            assert_eq!(
                (scoped["valid"].clone(), scoped["reason"].clone()),
                (json!(false), json!("scope"))
            );
        }
    }

    /// A url that puts `{id}` somewhere other than the last path segment leaves that segment to
    /// an unsigned code: it is read as the id, and the document match decides.
    #[test]
    fn unsigned_url_codes_take_any_last_path_segment() {
        let d = digest(&document());
        let other = json!({ "type": "document", "properties": {}, "children": [] });

        for (code, id) in [
            (format!("https://verify.example.com/check/?doc=OH-2026-0417&v=1&d={d}&p=1/1"), ""),
            (
                format!("https://verify.example.com/v/OH%202026%2F0417?v=1&d={d}&p=1/1"),
                "OH%202026%2F0417",
            ),
        ] {
            let matching = check(&code, None, Some(&document()), None);
            let different = check(&code, None, Some(&other), None);

            assert_eq!(
                (matching["valid"].clone(), matching["id"].clone(), matching.get("reason")),
                (json!(true), json!(id), None),
                "{code}"
            );
            assert_eq!(
                (different["valid"].clone(), different["reason"].clone()),
                (json!(false), json!("document")),
                "{code}"
            );

            // The same shapes with a signature are not codes a stamp signed.
            let signed = check(&format!("{code}&s=xyz"), None, Some(&document()), None);

            assert_eq!(
                (signed["valid"].clone(), signed["reason"].clone()),
                (json!(false), json!("not a Pressjet verification code")),
                "{code}"
            );
        }

        // The digest keeps its shape, and the segment is a bounded text without control
        // characters.
        let segment = |segment: &str| {
            parse(&format!("https://verify.example.com/v/{segment}?v=1&d={d}&p=1/1")).is_some()
        };

        assert!(segment(&"A".repeat(200)));
        assert!(!segment(&"A".repeat(201)));
        assert!(!segment("OH\u{7}1"));
        assert!(parse("https://verify.example.com/v/OH%201?v=1&d=short&p=1/1").is_none());
    }

    type Fields = (String, String, u32, u32, Option<String>, Option<String>);

    fn fields(code: &str) -> Option<Fields> {
        parse(code)
            .map(|code| (code.id, code.digest, code.page, code.total, code.scope, code.signature))
    }

    /// Every signed code the other tests use, and signed codes of the url shapes an unsigned code
    /// may take, read exactly as they did before unsigned url codes took any last path segment.
    #[test]
    fn signed_codes_parse_as_strictly_as_before() {
        const D: &str = "abcdefghijklmnopqrstuv";
        const L: &str = LEGACY_DIGEST;
        let scope = "0123456789abcdef";
        let read = |id: &str, digest: &str, page, total, scope: Option<&str>, signature: &str| {
            Some((
                id.to_owned(),
                digest.to_owned(),
                page,
                total,
                scope.map(str::to_owned),
                Some(signature.to_owned()),
            ))
        };

        for (code, expected) in [
            (
                format!("https://verify.example/v/OH-1?v=1&d={D}&p=3/19&s=xyz"),
                read("OH-1", D, 3, 19, None, "xyz"),
            ),
            (format!("PJV1:OH-1:{D}:3/19:{scope}:xyz"), read("OH-1", D, 3, 19, Some(scope), "xyz")),
            (format!("PJV1:OH-1:{D}:3/19:not-a-scope:xyz"), None),
            (format!("https://verify.example/v/OH-1?v=1&d={D}&p=3/19&k=XYZ&s=xyz"), None),
            (
                format!("PJV1:OH-2026-0417:{L}:1/1:{LEGACY_SIGNATURE}"),
                read("OH-2026-0417", L, 1, 1, None, LEGACY_SIGNATURE),
            ),
            (
                format!("https://verify.example.com/check?id=OH-2026-0417&v=1&d={L}&p=1/1&s=xyz"),
                read("OH-2026-0417", L, 1, 1, None, "xyz"),
            ),
            (format!("PJV1:{scope}|OH-2026-0417:{L}:1/1:xyz"), None),
            (format!("PJV1:{scope}:OH-2026-0417|{L}:1/1:xyz"), None),
            (
                format!(
                    "https://verify.example.com/check?id={scope}|OH-2026-0417&v=1&d={L}&p=1/1&s=xyz"
                ),
                None,
            ),
            (
                format!(
                    "https://verify.example.com/check?id={scope}&v=1&d=OH-2026-0417|{L}&p=1/1&s=xyz"
                ),
                None,
            ),
            (format!("https://verify.example.com/check/?doc=OH-1&v=1&d={D}&p=1/1&s=xyz"), None),
            (format!("https://verify.example.com/v/OH%2F1?v=1&d={D}&p=1/1&s=xyz"), None),
            (
                format!("https://verify.example.com/v/OH-1?v=1&d={D}&p=1/1&s="),
                read("OH-1", D, 1, 1, None, ""),
            ),
            (format!("https://verify.example.com/v/?v=1&d={D}&p=1/1&s="), None),
            (
                format!("https://verify.example.com/v/{}?v=1&d={D}&p=1/1&s=xyz", "A".repeat(65)),
                None,
            ),
            (format!("https://verify.example.com/v/?v=1&d={D}&p=1/1&k={scope}&s=xyz"), None),
        ] {
            assert_eq!(fields(&code), expected, "{code}");
        }
    }
}
