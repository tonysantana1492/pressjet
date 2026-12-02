//! Fixtures shared by the envelope tests.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use serde_json::Value;

use crate::envelope::canonical::{seal_envelope, seal_revision, sha256_hex};
use crate::envelope::chain;
use crate::envelope::rules::{
    CONSENT_VERSION, ClientFacts, Decided, DecisionImages, DecisionInput, decide, open,
};
use crate::envelope::{
    Action, Envelope, EnvelopeError, Event, EventKind, FieldInput, Final, Instant, KeyRing,
    PageSize, Participant, Receipt, Revision, RevisionSource, SCHEMA_VERSION, Seal, SigningField,
    SigningMark, Status, Transition, Voided, prepare_pdf,
};
use crate::limits::Limits;
use crate::stamp::tests::build;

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

/// An instant from its RFC 3339 spelling.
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
fn sample_revision(second_mark: SigningMark) -> Revision {
    let mut second = field("sig:empresa", "empresa", 640.7);
    second.mark = second_mark;
    let mut revision = Revision {
        id: "Jm3cJm3cJm3cJm3cJm3cJm3cJm3cJm3c".into(),
        source: RevisionSource::Template,
        template_id: Some("servicio".into()),
        template_sha256: Some(hash('1')),
        pdf_sha256: hash('2'),
        pages: vec![PageSize { width: 595.28, height: 841.89 }],
        fields: vec![field("sig:cliente", "cliente", 0.3), second],
        seal: blank_seal(),
    };
    seal_revision(&mut revision, &keys()).unwrap();
    revision
}

pub(crate) fn sample_envelope() -> Envelope {
    let revision = sample_revision(SigningMark::Signature);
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

/// Renders `value` as JSON text. `reverse` reverses members; `leaf` may replace the text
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

const F32_KEYS: [&str; 4] = ["x", "y", "width", "height"];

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

/// A copy of `value` with the one scalar at `path` changed. Enum members become another valid
/// variant, so the seal check, not the parser, has to refuse them.
pub(crate) fn change_leaf(value: &Value, path: &[Segment]) -> Value {
    let mut copy = value.clone();
    let mut node = &mut copy;
    let mut last = "";
    for segment in path {
        node = match segment {
            Segment::Key(name) => {
                last = name;
                node.get_mut(name.as_str()).unwrap()
            }
            Segment::Index(index) => node.get_mut(*index).unwrap(),
        };
    }
    *node = match &*node {
        Value::String(text) => Value::String(match (last, text.as_str()) {
            ("status", "open") => "declined".into(),
            ("status", _) => "open".into(),
            ("source", "template") => "pdf".into(),
            ("source", _) => "template".into(),
            ("mark", "signature") => "initials".into(),
            ("mark", _) => "signature".into(),
            ("action", "accept") => "decline".into(),
            ("action", _) => "accept".into(),
            _ => format!("{text}x"),
        }),
        Value::Number(number) => match number.as_u64() {
            Some(whole) => Value::from(whole + 1),
            None => Value::from(number.as_f64().unwrap() + 1.0),
        },
        other => panic!("no envelope leaf is a {other}"),
    };
    copy
}

fn full_receipt(role: &str, email: &str, participant: char, ip: &str) -> Receipt {
    Receipt {
        receipt_id: participant.to_string().repeat(31) + "r",
        role: role.into(),
        action: Action::Accept,
        envelope_id: "q".repeat(32),
        revision_id: "Jm3cJm3cJm3cJm3cJm3cJm3cJm3cJm3c".into(),
        pdf_sha256: hash('2'),
        name: Some("Ana Ruiz".into()),
        email: email.into(),
        participant_id: participant.to_string().repeat(32),
        access_method: "invitation-link".into(),
        consent_version: Some("pressjet-en-v1".into()),
        consent: Some(
            "I have reviewed this version of the agreement and agree to sign it electronically."
                .into(),
        ),
        prior_acceptance_id: Some("p".repeat(32)),
        accepted_at: t("2026-12-02T10:05:00.250Z"),
        initials: Some("AR".into()),
        ip_address: Some(ip.parse().unwrap()),
        ip_address_source: Some("integrator".into()),
        user_agent: Some("Mozilla/5.0".into()),
        signature_image_sha256: Some(hash('7')),
        initials_image_sha256: Some(hash('8')),
    }
}

/// A sealed, voided envelope with both signers accepted and every optional member filled,
/// one IPv4 and one IPv6 address.
pub(crate) fn full_envelope() -> Envelope {
    let participant = |position, role: &str, email: &str, id: char, ip: &str| Participant {
        id: id.to_string().repeat(32),
        position,
        role: role.into(),
        email: email.into(),
        token_sha256: hash('3'),
        request_sha256: Some(hash('4')),
        decision: Some(full_receipt(role, email, id, ip)),
    };
    let mut envelope = Envelope {
        schema_version: SCHEMA_VERSION,
        envelope_id: "q".repeat(32),
        version: 6,
        status: Status::Voided,
        created_at: t("2026-12-02T10:00:00.123Z"),
        expires_at: t("2026-12-09T10:00:00.123Z"),
        token_kid: "b".into(),
        revision: sample_revision(SigningMark::Initials),
        participants: vec![
            participant(0, "cliente", "ana@example.test", 'a', "203.0.113.9"),
            participant(1, "empresa", "luis@example.test", 'b', "2001:db8::8a2e:370:7334"),
        ],
        final_: Some(Final {
            pdf_sha256: hash('9'),
            evidence_sha256: hash('e'),
            sealed_at: t("2026-12-02T10:09:00.500Z"),
        }),
        voided: Some(Voided {
            at: t("2026-12-03T08:00:00.001Z"),
            reason: "Signed by mistake".into(),
        }),
        head_hash: hash('6'),
        seal: blank_seal(),
    };
    seal_envelope(&mut envelope, &keys()).unwrap();
    envelope
}

/// Integer members written as integral floats (`2` becomes `2.0`).
pub(crate) fn floats_for_integers(value: &Value) -> String {
    rendered(value, false, &|key, leaf| {
        (["version", "position", "page", "schemaVersion"].contains(&key) && leaf.is_number())
            .then(|| format!("{leaf}.0"))
    })
}

fn hand_accept(envelope: &mut Envelope, index: usize, at: Instant) -> String {
    let revision_id = envelope.revision.id.clone();
    let pdf_sha256 = envelope.revision.pdf_sha256.clone();
    let envelope_id = envelope.envelope_id.clone();
    let participant = &mut envelope.participants[index];
    let receipt_id = chain::receipt_id(&participant.id);
    participant.decision = Some(Receipt {
        receipt_id: receipt_id.clone(),
        role: participant.role.clone(),
        action: Action::Accept,
        envelope_id,
        revision_id,
        pdf_sha256,
        name: Some("Ana Ruiz".into()),
        email: participant.email.clone(),
        participant_id: participant.id.clone(),
        access_method: "invitation-link".into(),
        consent_version: None,
        consent: None,
        prior_acceptance_id: None,
        accepted_at: at,
        initials: None,
        ip_address: None,
        ip_address_source: None,
        user_agent: None,
        signature_image_sha256: None,
        initials_image_sha256: None,
    });
    receipt_id
}

/// The sample envelope as `open` would leave it: version 0, the genesis head, nobody decided,
/// ids and token hashes derived the way the module derives them, sealed with `keys`.
pub(crate) fn fresh_envelope_with(keys: &KeyRing) -> Envelope {
    let mut envelope = sample_envelope();
    envelope.version = 0;
    envelope.head_hash = chain::GENESIS.into();
    envelope.envelope_id = chain::envelope_id(&envelope.revision.id);
    for index in 0..envelope.participants.len() {
        let id =
            chain::participant_id(&envelope.envelope_id, envelope.participants[index].position);
        let participant = &mut envelope.participants[index];
        participant.id = id;
        participant.decision = None;
        participant.request_sha256 = None;
    }
    for index in 0..envelope.participants.len() {
        let token = chain::token(&envelope, &envelope.participants[index], keys).unwrap();
        envelope.participants[index].token_sha256 = sha256_hex(token.as_bytes());
    }
    seal_envelope(&mut envelope, keys).unwrap();
    envelope
}

pub(crate) fn fresh_envelope() -> Envelope {
    fresh_envelope_with(&keys())
}

/// The two-signer happy path: opened, accepted, accepted, sealed.
pub(crate) fn four_events_with(keys: &KeyRing) -> (Envelope, Vec<Event>) {
    let mut envelope = fresh_envelope_with(keys);
    let mut events = Vec::new();
    let ids: Vec<String> = envelope.participants.iter().map(|p| p.id.clone()).collect();
    let revision_id = envelope.revision.id.clone();
    events.push(
        chain::advance(
            &mut envelope,
            EventKind::Opened { revision_id, participant_ids: ids.clone() },
            t("2026-12-02T10:00:00.123Z"),
            keys,
        )
        .unwrap(),
    );
    let first = t("2026-12-02T10:05:00.250Z");
    let receipt_id = hand_accept(&mut envelope, 0, first);
    let kind = EventKind::Accepted { participant_id: ids[0].clone(), receipt_id };
    events.push(chain::advance(&mut envelope, kind, first, keys).unwrap());
    let second = t("2026-12-02T10:07:00.500Z");
    let receipt_id = hand_accept(&mut envelope, 1, second);
    envelope.status = Status::Finalizing;
    let kind = EventKind::Accepted { participant_id: ids[1].clone(), receipt_id };
    events.push(chain::advance(&mut envelope, kind, second, keys).unwrap());
    let sealed = t("2026-12-02T10:09:00.500Z");
    envelope.status = Status::Available;
    envelope.final_ =
        Some(Final { pdf_sha256: hash('9'), evidence_sha256: hash('e'), sealed_at: sealed });
    let kind = EventKind::Sealed { pdf_sha256: hash('9'), evidence_sha256: hash('e') };
    events.push(chain::advance(&mut envelope, kind, sealed, keys).unwrap());
    (envelope, events)
}

pub(crate) fn four_events() -> (Envelope, Vec<Event>) {
    four_events_with(&keys())
}

/// A letter-size, one-page PDF.
pub(crate) fn letter() -> Vec<u8> {
    build(0, 1.0, |doc, _| {
        let id = *doc.get_pages().values().next().unwrap();
        let page = doc.get_dictionary_mut(id).unwrap();
        page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
        page.remove(b"CropBox");
    })
}

pub(crate) fn field_input(role: &str, mark: SigningMark, y: f32, width: f32) -> FieldInput {
    FieldInput { role: role.into(), mark, page: 1, x: 50.0, y, width, height: 20.0 }
}

/// The role of the signer at `index`: `cliente`, `empresa`, then `signer-3` and so on.
pub(crate) fn role_of(index: usize) -> String {
    match index {
        0 => "cliente".into(),
        1 => "empresa".into(),
        n => format!("signer-{}", n + 1),
    }
}

/// A revision of a letter page with one signature box per signer, stacked 24 points apart.
pub(crate) fn revision_for(signers: usize) -> Revision {
    let fields: Vec<FieldInput> = (0..signers)
        .map(|n| field_input(&role_of(n), SigningMark::Signature, 20.0 + 24.0 * n as f32, 200.0))
        .collect();
    prepare_pdf(&letter(), &fields, [7; 24], &keys(), &Limits::default()).unwrap()
}

pub(crate) fn opened_from(revision: &Revision, signers: usize) -> Envelope {
    let emails: Vec<String> = (0..signers).map(|n| format!("s{n}@example.test")).collect();
    open(revision, &emails, None, t("2026-12-02T10:00:00.123Z"), &keys()).unwrap().envelope
}

/// The invitation token of the signer at `position`.
pub(crate) fn token_of(envelope: &Envelope, position: usize) -> String {
    chain::token(envelope, &envelope.participants[position], &keys()).unwrap()
}

/// A plain acceptance of what the envelope shows the signer at `position` today.
pub(crate) fn acceptance(envelope: &Envelope, position: usize) -> DecisionInput {
    DecisionInput {
        action: Action::Accept,
        name: Some("Ana Ruiz".into()),
        initials: None,
        revision_id: envelope.revision.id.clone(),
        pdf_sha256: envelope.revision.pdf_sha256.clone(),
        prior_acceptance_id: position.checked_sub(1).and_then(|before| {
            envelope.participants[before].decision.as_ref().map(|r| r.receipt_id.clone())
        }),
        consent_version: Some(CONSENT_VERSION.into()),
        consent: true,
    }
}

pub(crate) fn declination(envelope: &Envelope, position: usize) -> DecisionInput {
    DecisionInput {
        action: Action::Decline,
        name: None,
        consent_version: None,
        consent: false,
        ..acceptance(envelope, position)
    }
}

pub(crate) fn client() -> ClientFacts {
    ClientFacts {
        ip_address: Some("203.0.113.9".parse().unwrap()),
        user_agent: Some("Mozilla/5.0".into()),
    }
}

/// Decides for the signer at `position` with the real `decide` one minute after the previous
/// step; the envelope is replaced by the result and the transition returned.
pub(crate) fn decide_for(
    envelope: &mut Envelope,
    position: usize,
    input: &DecisionInput,
) -> Result<Decided, EnvelopeError> {
    let token = token_of(envelope, position);
    let at = t("2026-12-02T10:00:00.123Z");
    let at = Instant::from_unix_millis(at.unix_millis() + 60_000 * (position as i64 + 1)).unwrap();
    let decided =
        decide(envelope, &token, input, &client(), DecisionImages::default(), at, &keys())?;
    if let Some(transition) = &decided.transition {
        *envelope = transition.envelope.clone();
    }
    Ok(decided)
}

/// The signer at `position` accepts with the real `decide`.
pub(crate) fn accept(envelope: &mut Envelope, position: usize) -> Transition {
    let input = acceptance(envelope, position);
    decide_for(envelope, position, &input).unwrap().transition.unwrap()
}

/// The signer at `position` declines with the real `decide`.
pub(crate) fn decline(envelope: &mut Envelope, position: usize) -> Transition {
    let input = declination(envelope, position);
    decide_for(envelope, position, &input).unwrap().transition.unwrap()
}
