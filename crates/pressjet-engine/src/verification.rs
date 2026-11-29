//! Verification codes: a code on every page that names the document, carries a digest of the
//! source it was rendered from and the page it is on, and, when the deployment holds a key, an
//! Ed25519 signature of that identity, so a printed or scanned copy can be traced to its original
//! and checked offline.
//!
//! The digest covers the source document, not the PDF: the code is part of the PDF, so the PDF
//! cannot contain its own digest. Keep the source (or its digest) with the record of the
//! document, and a copy proves which version it is.

use std::cell::RefCell;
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
static PUBLIC_KEY: OnceLock<VerifyingKey> = OnceLock::new();

/// Install a verification-only key for a process that must never sign verification codes.
pub fn install_verification_public_key(encoded: &str) -> Result<(), String> {
    let bytes = URL_SAFE_NO_PAD.decode(encoded).map_err(|_| "invalid verification public key")?;
    let bytes =
        bytes.as_slice().try_into().map_err(|_| "invalid verification public key length")?;
    let key = VerifyingKey::from_bytes(bytes).map_err(|_| "invalid verification public key")?;
    PUBLIC_KEY.set(key).map_err(|_| "a verification public key is already installed".into())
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

    if !(1..=64).contains(&id.len())
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:/".contains(c))
    {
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

    let settings = settings(layout).filter(|_| {
        layout
            .and_then(|layout| layout.pointer("/properties/verification"))
            .and_then(problem)
            .is_none()
    })?;
    let layout = layout?;
    let id = settings.get("id")?.as_str()?;
    let format = settings.get("format").and_then(Value::as_str).unwrap_or("qr");
    let position = settings.get("position").and_then(Value::as_str).unwrap_or("bottom-right");
    let size = settings.get("size").and_then(Value::as_f64);
    let inset = settings.get("inset").and_then(Value::as_f64);
    let caption = settings.get("caption").and_then(Value::as_bool).unwrap_or(true);
    let digest = digest(layout);
    let signature = KEY.get().is_some();

    if signature {
        IDENTITY
            .with(|identity| identity.replace(Some(Rc::from(format!("{VERSION}|{id}|{digest}")))));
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
            let signature_part = if signature { "&s={signature}" } else { "" };

            format!(
                "{base}{joiner}{id_part}v=1&d={digest}&p={{pageNumber}}/{{totalPages}}{signature_part}"
            )
        }
        None => {
            let signature_part = if signature { ":{signature}" } else { "" };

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
    let parsed = parse(code.trim());
    let Some((id, digest, page, total, signature)) = parsed else {
        return json!({ "valid": false, "reason": "not a Pressjet verification code" });
    };
    let key = public_key
        .and_then(|key| URL_SAFE_NO_PAD.decode(key.trim()).ok())
        .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok())
        .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        .or_else(|| KEY.get().map(SigningKey::verifying_key))
        .or_else(|| PUBLIC_KEY.get().copied());
    let signed = match (&signature, key) {
        (Some(signature), Some(key)) => {
            let message = format!("{VERSION}|{id}|{digest}|{total}");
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
    let valid = signed != Some(false) && matches != Some(false) && page >= 1 && page <= total;
    let mut answer = json!({
        "valid": valid,
        "id": id,
        "digest": digest,
        "page": page,
        "totalPages": total,
        "signature": match signed { Some(true) => "valid", Some(false) => "invalid", None if signature.is_some() => "unchecked", None => "absent" },
    });

    if let Some(matches) = matches {
        answer["documentMatches"] = json!(matches);
    }

    answer
}

/// The id, digest, page, page count and signature of a code, in either form.
fn parse(code: &str) -> Option<(String, String, u32, u32, Option<String>)> {
    let pages = |text: &str| -> Option<(u32, u32)> {
        let (page, total) = text.split_once('/')?;

        Some((page.parse().ok()?, total.parse().ok()?))
    };

    if let Some(rest) = code.strip_prefix(&format!("{VERSION}:")) {
        let parts: Vec<&str> = rest.split(':').collect();
        let (page, total) = pages(parts.get(2)?)?;

        return Some((
            parts.first()?.to_string(),
            parts.get(1)?.to_string(),
            page,
            total,
            parts.get(3).map(|s| s.to_string()),
        ));
    }

    let (address, query) = code.split_once('?')?;
    let field = |name: &str| {
        query.split('&').find_map(|pair| {
            pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value.to_owned())
        })
    };
    let id = field("id").or_else(|| address.rsplit('/').next().map(str::to_owned))?;
    let (page, total) = pages(&field("p")?)?;

    (field("v").as_deref() == Some("1")).then_some(())?;

    Some((id, field("d")?, page, total, field("s")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{digest, parse, stamp, verify};

    fn document() -> serde_json::Value {
        json!({ "type": "document", "properties": { "title": "Lease", "verification": { "id": "OH-2026-0417" } },
                "children": [{ "type": "page", "properties": {}, "children": [] }] })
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
        let plain = parse("PJV1:OH-1:abc:3/19").expect("a code");
        let url = parse("https://verify.example/v/OH-1?v=1&d=abc&p=3/19&s=xyz").expect("a code");

        assert_eq!((plain.0.as_str(), plain.2, plain.3, plain.4), ("OH-1", 3, 19, None));
        assert_eq!((url.0.as_str(), url.4.as_deref()), ("OH-1", Some("xyz")));
        assert_eq!(
            verify("PJV1:OH-1:abc:3/19", None, Some(&document()))["documentMatches"],
            json!(false)
        );
        assert_eq!(verify("PJV1:OH-1:abc:20/19", None, None)["valid"], json!(false));
        assert_eq!(verify("hello", None, None)["valid"], json!(false));
    }
}
