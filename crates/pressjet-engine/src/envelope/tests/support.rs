//! Fixtures shared by the envelope tests.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use serde_json::Value;

use crate::envelope::canonical::{seal_envelope, seal_revision};
use crate::envelope::{
    Action, Envelope, Instant, KeyRing, PageSize, Participant, Receipt, Revision, RevisionSource,
    SCHEMA_VERSION, Seal, SigningField, SigningMark, Status,
};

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

fn hash(ch: char) -> String {
    ch.to_string().repeat(64)
}

fn field(anchor: &str, role: &str, y: f32) -> SigningField {
    SigningField {
        anchor_id: anchor.into(),
        role: role.into(),
        mark: SigningMark::Signature,
        page: 1,
        x: 72.1,
        y,
        width: 180.0,
        height: 40.0,
    }
}

fn blank_seal() -> Seal {
    Seal { kid: String::new(), mac: String::new() }
}

/// A sealed two-signer envelope: the first signer accepted, the second is pending. Fields sit at
/// `x: 72.1` and `y: 0.3` / `640.7`.
pub(crate) fn sample_envelope() -> Envelope {
    let mut revision = Revision {
        id: "Jm3cJm3cJm3cJm3cJm3cJm3cJm3cJm3c".into(),
        source: RevisionSource::Template,
        template_id: Some("servicio".into()),
        template_sha256: Some(hash('1')),
        pdf_sha256: hash('2'),
        pages: vec![PageSize { width: 595.28, height: 841.89 }],
        fields: vec![field("sig:cliente", "cliente", 0.3), field("sig:empresa", "empresa", 640.7)],
        seal: blank_seal(),
    };
    seal_revision(&mut revision, &keys()).unwrap();
    let receipt = Receipt {
        receipt_id: "r".repeat(32),
        role: "cliente".into(),
        action: Action::Accept,
        envelope_id: "q".repeat(32),
        revision_id: revision.id.clone(),
        pdf_sha256: revision.pdf_sha256.clone(),
        name: Some("Ana Ruiz".into()),
        email: "ana@example.test".into(),
        participant_id: "a".repeat(32),
        access_method: "invitation-link".into(),
        consent_version: Some("pressjet-en-v1".into()),
        consent: Some(
            "I have reviewed this version of the agreement and agree to sign it electronically."
                .into(),
        ),
        prior_acceptance_id: None,
        accepted_at: t("2026-12-02T10:05:00.250Z"),
        initials: None,
        ip_address: Some("203.0.113.9".parse().unwrap()),
        ip_address_source: Some("integrator".into()),
        user_agent: Some("Mozilla/5.0".into()),
        signature_image_sha256: None,
        initials_image_sha256: None,
    };
    let participants = vec![
        Participant {
            id: "a".repeat(32),
            position: 0,
            role: "cliente".into(),
            email: "ana@example.test".into(),
            token_sha256: hash('3'),
            request_sha256: Some(hash('4')),
            decision: Some(receipt),
        },
        Participant {
            id: "b".repeat(32),
            position: 1,
            role: "empresa".into(),
            email: "luis@example.test".into(),
            token_sha256: hash('5'),
            request_sha256: None,
            decision: None,
        },
    ];
    let mut envelope = Envelope {
        schema_version: SCHEMA_VERSION,
        envelope_id: "q".repeat(32),
        version: 2,
        status: Status::Open,
        created_at: t("2026-12-02T10:00:00.123Z"),
        expires_at: t("2026-12-09T10:00:00.123Z"),
        token_kid: "a".into(),
        revision,
        participants,
        final_: None,
        voided: None,
        head_hash: hash('6'),
        seal: blank_seal(),
    };
    seal_envelope(&mut envelope, &keys()).unwrap();
    envelope
}

/// Renders `value` as JSON text. `member_order` may reverse members; `leaf` may replace the text
/// of a scalar, given the key it sits under.
fn render(
    value: &Value,
    key: &str,
    reverse: bool,
    leaf: &dyn Fn(&str, &Value) -> Option<String>,
    out: &mut String,
) {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            if reverse {
                entries.reverse();
            }
            out.push('{');
            for (index, (name, member)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(name.clone()).to_string());
                out.push(':');
                render(member, name, reverse, leaf, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                render(item, key, reverse, leaf, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&leaf(key, scalar).unwrap_or_else(|| scalar.to_string())),
    }
}

fn rendered(value: &Value, reverse: bool, leaf: &dyn Fn(&str, &Value) -> Option<String>) -> String {
    let mut out = String::new();
    render(value, "", reverse, leaf, &mut out);
    out
}

const F32_KEYS: [&str; 6] = ["x", "y", "width", "height", "width", "height"];

fn f32_leaf(key: &str, value: &Value) -> Option<f64> {
    (F32_KEYS.contains(&key) && value.is_number()).then(|| value.as_f64().unwrap())
}

/// Reversed member order at every level.
pub(crate) fn reorder_keys(value: &Value) -> String {
    rendered(value, true, &|_, _| None)
}

/// Every f32 written as the double it widens to.
pub(crate) fn widen_numbers(value: &Value) -> String {
    rendered(value, false, &|key, leaf| {
        f32_leaf(key, leaf).map(|number| format!("{:?}", f64::from(number as f32)))
    })
}

/// `180` becomes `180.0` and `0.3` becomes `0.30`.
pub(crate) fn with_trailing_zeros(value: &Value) -> String {
    rendered(value, false, &|key, leaf| {
        f32_leaf(key, leaf).map(|_| {
            let text = leaf.to_string();
            if text.contains('.') { format!("{text}0") } else { format!("{text}.0") }
        })
    })
}

/// `...00.000Z` becomes `...00.000000<offset>`.
pub(crate) fn respell_instants(value: &Value, offset: &str) -> String {
    rendered(value, false, &|_, leaf| {
        let text = leaf.as_str()?;
        Instant::parse(text)?;
        let stem = text.strip_suffix('Z')?;
        Some(Value::String(format!("{stem}000{offset}")).to_string())
    })
}

/// `createdAt` loses its milliseconds.
pub(crate) fn truncate_instants_to_seconds(value: &Value) -> String {
    rendered(value, false, &|key, leaf| {
        (key == "createdAt").then(|| {
            let text = leaf.as_str().unwrap();
            Value::String(format!("{}Z", &text[..19])).to_string()
        })
    })
}

#[derive(Clone, Debug)]
pub(crate) enum Segment {
    Key(String),
    Index(usize),
}

/// The path of every scalar in `value`.
pub(crate) fn leaf_paths(value: &Value) -> Vec<Vec<Segment>> {
    fn walk(value: &Value, path: &mut Vec<Segment>, out: &mut Vec<Vec<Segment>>) {
        match value {
            Value::Object(map) => {
                for (name, member) in map {
                    path.push(Segment::Key(name.clone()));
                    walk(member, path, out);
                    path.pop();
                }
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    path.push(Segment::Index(index));
                    walk(item, path, out);
                    path.pop();
                }
            }
            _ => out.push(path.clone()),
        }
    }
    let mut out = Vec::new();
    walk(value, &mut Vec::new(), &mut out);
    out
}

/// A copy of `value` with the one scalar at `path` changed.
pub(crate) fn change_leaf(value: &Value, path: &[Segment]) -> Value {
    let mut copy = value.clone();
    let mut node = &mut copy;
    for segment in path {
        node = match segment {
            Segment::Key(name) => node.get_mut(name.as_str()).unwrap(),
            Segment::Index(index) => node.get_mut(*index).unwrap(),
        };
    }
    *node = match &*node {
        Value::String(text) => Value::String(format!("{text}x")),
        Value::Number(number) => match number.as_u64() {
            Some(whole) => Value::from(whole + 1),
            None => Value::from(number.as_f64().unwrap() + 1.0),
        },
        Value::Bool(flag) => Value::Bool(!*flag),
        Value::Null => Value::String("x".into()),
        other => other.clone(),
    };
    copy
}
