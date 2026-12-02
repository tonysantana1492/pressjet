use serde_json::Value;

use super::support::{self, t};
use crate::envelope::canonical::{seal_envelope, sha256_hex};
use crate::envelope::chain::{
    GENESIS, advance, envelope_id, event_canonical, participant_for_token, participant_id,
    receipt_id, token,
};
use crate::envelope::{
    Effect, EffectKind, Envelope, EnvelopeError, Event, EventKind, KeyRing, Status, effects, verify,
};

fn accepted(n: u8) -> EventKind {
    EventKind::Accepted { participant_id: format!("p{n}"), receipt_id: format!("r{n}") }
}

fn broken_at(result: Result<(), EnvelopeError>) -> u64 {
    match result {
        Err(EnvelopeError::EventChainBroken { seq }) => seq,
        other => panic!("expected a broken chain, got {other:?}"),
    }
}

#[test]
fn ids_are_derived_and_stable() {
    let id = envelope_id("Jm3cJm3cJm3cJm3cJm3cJm3cJm3cJm3c");
    assert_eq!(id, envelope_id("Jm3cJm3cJm3cJm3cJm3cJm3cJm3cJm3c"));
    assert_ne!(id, envelope_id("Jm3cJm3cJm3cJm3cJm3cJm3cJm3cJm3d"));
    let base64url = |text: &str| {
        text.len() == 32 && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    let first = participant_id(&id, 0);
    let second = participant_id(&id, 1);
    assert_ne!(first, second);
    assert_ne!(first, participant_id(&envelope_id("other"), 0));
    let receipt = receipt_id(&first);
    assert_ne!(receipt, first);
    assert_ne!(receipt, receipt_id(&second));
    for text in [&id, &first, &second, &receipt] {
        assert!(base64url(text), "{text}");
    }
    assert_eq!((GENESIS.len(), GENESIS.chars().all(|c| c == '0')), (64, true));
}

#[test]
fn events_link_and_hash() {
    let keys = support::keys();
    let mut envelope = support::fresh_envelope();
    let mut events = Vec::new();
    for n in 1..=3u8 {
        events.push(
            advance(&mut envelope, accepted(n), t("2026-12-02T10:00:00.123Z"), &keys).unwrap(),
        );
    }
    assert_eq!(envelope.version, 3);
    assert_eq!(events.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(events[0].prev_hash, GENESIS);
    assert_eq!(events[1].prev_hash, events[0].hash);
    assert_eq!(events[2].prev_hash, events[1].hash);
    assert_eq!(envelope.head_hash, events[2].hash);
    assert!(events.iter().all(|e| e.envelope_id == envelope.envelope_id && e.hash.len() == 64));
    assert_eq!(envelope.seal.kid, "a");
    assert!(verify(&envelope, Some(&events), &keys).is_ok());
}

#[test]
fn verify_reports_the_first_broken_event() {
    let keys = support::keys();
    let (envelope, events) = support::four_events();
    assert_eq!(envelope.version, 4);
    assert!(verify(&envelope, Some(&events), &keys).is_ok());
    assert!(verify(&envelope, None, &keys).is_ok());

    let mut dropped = events.clone();
    dropped.remove(1);
    assert_eq!(broken_at(verify(&envelope, Some(&dropped), &keys)), 2);

    let mut edited = events.clone();
    edited[2].kind = accepted(9);
    assert_eq!(broken_at(verify(&envelope, Some(&edited), &keys)), 3);

    let mut reordered = events.clone();
    reordered.swap(2, 3);
    assert_eq!(broken_at(verify(&envelope, Some(&reordered), &keys)), 3);

    assert_eq!(broken_at(verify(&envelope, Some(&events[..3]), &keys)), 4);
    assert_eq!(broken_at(verify(&envelope, Some(&[]), &keys)), 1);
    let mut longer = events.clone();
    longer.push(events[3].clone());
    assert_eq!(broken_at(verify(&envelope, Some(&longer), &keys)), 5);

    let mut foreign = events.clone();
    foreign[0].envelope_id = "z".repeat(32);
    assert_eq!(broken_at(verify(&envelope, Some(&foreign), &keys)), 1);

    let mut relinked = events.clone();
    relinked[1].prev_hash = GENESIS.into();
    assert_eq!(broken_at(verify(&envelope, Some(&relinked), &keys)), 2);

    let mut forged = envelope.clone();
    forged.head_hash = events[2].hash.clone();
    seal_envelope(&mut forged, &keys).unwrap();
    assert_eq!(broken_at(verify(&forged, Some(&events), &keys)), 4);
}

#[test]
fn verify_checks_the_seal_first() {
    let keys = support::keys();
    let (mut envelope, events) = support::four_events();
    envelope.status = Status::Voided;
    let error = verify(&envelope, Some(&events), &keys).unwrap_err();
    assert_eq!(error.code(), "envelope_seal_invalid");
}

fn with_status(envelope: &Envelope, status: Status) -> Envelope {
    let mut copy = envelope.clone();
    copy.status = status;
    seal_envelope(&mut copy, &support::keys()).unwrap();
    copy
}

fn invite(effect: &Effect) -> (&str, &str) {
    match &effect.kind {
        EffectKind::Invite { participant_id, token, .. } => (participant_id, token),
        other => panic!("expected an invitation, got {other:?}"),
    }
}

#[test]
fn effects_follow_the_status() {
    let keys = support::keys();
    let now = t("2026-12-03T00:00:00.000Z");
    let open = support::fresh_envelope();
    let first = open.participants[0].clone();
    let second = open.participants[1].clone();

    let found = effects(&open, now, &keys).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(invite(&found[0]).0, first.id);
    if let EffectKind::Invite { role, email, .. } = &found[0].kind {
        assert_eq!((role.as_str(), email.as_str()), ("cliente", "ana@example.test"));
    }
    let again = effects(&open, now, &keys).unwrap();
    assert_eq!(found, again);
    assert_eq!(found[0].effect_id.len(), 64);
    // the token satisfies participant_for_token
    let issued = invite(&found[0]).1;
    assert_eq!(participant_for_token(&open, issued).map(|p| p.id.clone()), Some(first.id.clone()));
    // Debug never prints the token.
    let printed = format!("{:?}", found[0]);
    assert!(!printed.contains(issued), "{printed}");
    assert!(printed.contains("token: \"<redacted>\""), "{printed}");
    assert!(printed.contains(&first.id) && printed.contains("ana@example.test"), "{printed}");

    let mut after_first = open.clone();
    after_first.participants[0].decision =
        support::four_events().0.participants[0].decision.clone();
    seal_envelope(&mut after_first, &keys).unwrap();
    let found = effects(&after_first, now, &keys).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(invite(&found[0]).0, second.id);
    assert_ne!(found[0].effect_id, again[0].effect_id);

    let late = t("2026-12-09T10:00:00.123Z");
    assert!(effects(&open, late, &keys).unwrap().is_empty());
    assert_eq!(effects(&open, t("2026-12-09T10:00:00.122Z"), &keys).unwrap().len(), 1);

    let seal = effects(&with_status(&open, Status::Finalizing), now, &keys).unwrap();
    assert_eq!(seal.len(), 1);
    assert_eq!(seal[0].kind, EffectKind::Seal {});
    assert_eq!(seal, effects(&with_status(&open, Status::Finalizing), now, &keys).unwrap());

    let done = effects(&with_status(&open, Status::Available), now, &keys).unwrap();
    assert_eq!(done.len(), 2);
    for (effect, expected) in done.iter().zip([&first, &second]) {
        match &effect.kind {
            EffectKind::NotifyCompletion { participant_id, role, email } => {
                assert_eq!(
                    (participant_id, role, email),
                    (&expected.id, &expected.role, &expected.email)
                );
            }
            other => panic!("{other:?}"),
        }
    }
    assert_ne!(done[0].effect_id, done[1].effect_id);

    for status in [Status::Voided, Status::Declined, Status::Revoked] {
        assert!(effects(&with_status(&open, status), now, &keys).unwrap().is_empty());
    }
}

#[test]
fn effect_json_has_a_flat_kind() {
    let keys = support::keys();
    let now = t("2026-12-03T00:00:00.000Z");
    let open = support::fresh_envelope();
    let invite = &effects(&open, now, &keys).unwrap()[0];
    let json: Value = serde_json::to_value(invite).unwrap();
    assert_eq!(json["kind"], "invite");
    for key in ["effectId", "participantId", "role", "email", "token"] {
        assert!(json.get(key).is_some(), "{key}");
    }
    let seal = &effects(&with_status(&open, Status::Finalizing), now, &keys).unwrap()[0];
    let json: Value = serde_json::to_value(seal).unwrap();
    assert_eq!(json.as_object().unwrap().len(), 2);
    assert_eq!(json["kind"], "seal");
    let done = &effects(&with_status(&open, Status::Available), now, &keys).unwrap()[0];
    assert_eq!(serde_json::to_value(done).unwrap()["kind"], "notifyCompletion");
}

fn only_b() -> KeyRing {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let b = URL_SAFE_NO_PAD.encode([2u8; 32]);
    KeyRing::from_json(format!(r#"{{"current":"b","keys":{{"b":"{b}"}}}}"#).as_bytes()).unwrap()
}

#[test]
fn rotation_keeps_old_envelopes_and_their_tokens() {
    let now = t("2026-12-03T00:00:00.000Z");
    let mut envelope = support::fresh_envelope();
    let before = effects(&envelope, now, &support::keys()).unwrap();
    assert_eq!(envelope.token_kid, "a");

    // An envelope sealed under `a` verifies when `b` is current.
    assert!(verify(&envelope, None, &support::keys_rotated()).is_ok());
    let rotated = effects(&envelope, now, &support::keys_rotated()).unwrap();
    assert_eq!(rotated, before);

    // advance re-seals with `b` but the tokens stay derived with `a`.
    let opened =
        EventKind::Opened { revision_id: envelope.revision.id.clone(), participant_ids: vec![] };
    advance(&mut envelope, opened, now, &support::keys_rotated()).unwrap();
    assert_eq!((envelope.seal.kid.as_str(), envelope.token_kid.as_str()), ("b", "a"));
    assert!(verify(&envelope, None, &support::keys_rotated()).is_ok());
    let after = effects(&envelope, now, &support::keys_rotated()).unwrap();
    assert_eq!(invite(&after[0]).1, invite(&before[0]).1);
    assert_eq!(after, before);

    // Without `a`, the seal made with `b` still verifies but a token cannot be issued.
    let error = effects(&envelope, now, &only_b()).unwrap_err();
    assert_eq!(error.code(), "signing_keys_not_configured");
    // An envelope sealed with `a` cannot be verified without `a`.
    let old = support::fresh_envelope();
    assert_eq!(verify(&old, None, &only_b()).unwrap_err().code(), "envelope_seal_invalid");
    assert_eq!(effects(&old, now, &only_b()).unwrap_err().code(), "envelope_seal_invalid");
}

#[test]
fn a_token_names_exactly_one_participant() {
    let keys = support::keys();
    let envelope = support::fresh_envelope();
    let (first, second) = (&envelope.participants[0], &envelope.participants[1]);
    let one = token(&envelope, first, &keys).unwrap();
    let two = token(&envelope, second, &keys).unwrap();
    assert_ne!(one, two);
    assert!(one.starts_with(&format!("{}.", envelope.envelope_id)));
    assert_eq!(token(&envelope, first, &keys).unwrap(), one);
    assert_eq!(participant_for_token(&envelope, &one).map(|p| &p.id), Some(&first.id));
    assert_eq!(participant_for_token(&envelope, &two).map(|p| &p.id), Some(&second.id));

    let mac = one.split_once('.').unwrap().1;
    let mut wrong_mac = one.clone();
    wrong_mac.pop();
    wrong_mac.push(if one.ends_with('A') { 'B' } else { 'A' });
    assert!(participant_for_token(&envelope, &wrong_mac).is_none());
    assert!(participant_for_token(&envelope, &format!("{}.{mac}", "z".repeat(32))).is_none());
    assert!(participant_for_token(&envelope, mac).is_none());
    assert!(participant_for_token(&envelope, "").is_none());

    // A token of another envelope names nobody here, even with the right mac of its own.
    let mut other = envelope.clone();
    other.envelope_id = envelope_id("another revision");
    let foreign = token(&other, &other.participants[0], &keys).unwrap();
    assert!(participant_for_token(&envelope, &foreign).is_none());
    // The prefix must equal the envelope id even when the hash matches.
    let mut moved = envelope.clone();
    moved.envelope_id = "y".repeat(32);
    assert!(participant_for_token(&moved, &one).is_none());
}

#[test]
fn events_read_and_write_one_shape() {
    let (_, events) = support::four_events();
    for event in &events {
        let json = event.to_json();
        assert_eq!(&Event::parse(&json).unwrap(), event);
        let value: Value = serde_json::from_slice(&json).unwrap();
        let keys: Vec<_> = value.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["envelopeId", "seq", "type", "at", "prevHash", "data", "hash"]);
        // The canonical bytes are the written form without `hash`.
        let mut without = value.clone();
        without.as_object_mut().unwrap().remove("hash");
        assert_eq!(event_canonical(event), serde_json::to_vec(&without).unwrap());
    }
    let types: Vec<_> = events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(types, ["opened", "accepted", "accepted", "sealed"]);
    let opened: Value = serde_json::from_slice(&events[0].to_json()).unwrap();
    assert!(opened["data"]["participantIds"].is_array());
    assert!(opened["data"]["revisionId"].is_string());
}

#[test]
fn event_kinds_round_trip() {
    let kinds = [
        EventKind::Declined { participant_id: "p".into(), receipt_id: "r".into() },
        EventKind::Revoked {},
        EventKind::Voided { reason: "mistake".into() },
    ];
    let mut envelope = support::fresh_envelope();
    for kind in kinds {
        let event =
            advance(&mut envelope, kind, t("2026-12-02T10:00:00.000Z"), &support::keys()).unwrap();
        assert_eq!(Event::parse(&event.to_json()).unwrap(), event);
    }
    let revoked = Event::parse(&{
        let mut e = support::fresh_envelope();
        advance(&mut e, EventKind::Revoked {}, t("2026-12-02T10:00:00.000Z"), &support::keys())
            .unwrap()
            .to_json()
    })
    .unwrap();
    let json: Value = serde_json::from_slice(&revoked.to_json()).unwrap();
    assert_eq!(json["data"], serde_json::json!({}));
}

#[test]
fn events_refuse_bad_shapes() {
    let (_, events) = support::four_events();
    let good: Value = serde_json::from_slice(&events[1].to_json()).unwrap();
    let refuse = |value: Value| {
        assert_eq!(
            Event::parse(value.to_string().as_bytes()).unwrap_err().code(),
            "envelope_seal_invalid",
            "{value}"
        );
    };
    let mut extra = good.clone();
    extra["extra"] = 1.into();
    refuse(extra);
    let mut extra_data = good.clone();
    extra_data["data"]["extra"] = 1.into();
    refuse(extra_data);
    let mut unknown = good.clone();
    unknown["type"] = "mystery".into();
    refuse(unknown);
    let mut fraction = good.clone();
    fraction["seq"] = serde_json::json!(2.5);
    refuse(fraction);
    let mut negative = good.clone();
    negative["seq"] = serde_json::json!(-2);
    refuse(negative);
    let mut missing = good.clone();
    missing.as_object_mut().unwrap().remove("data");
    refuse(missing);
    let mut bad_at = good.clone();
    bad_at["at"] = "yesterday".into();
    refuse(bad_at);
    assert_eq!(Event::parse(b"nope").unwrap_err().code(), "envelope_seal_invalid");

    // A store that wrote the sequence number as an integral float still reads.
    let text =
        String::from_utf8(events[1].to_json()).unwrap().replace(r#""seq":2"#, r#""seq":2.0"#);
    assert_eq!(Event::parse(text.as_bytes()).unwrap(), events[1]);
}

#[test]
fn the_chained_fixture_verifies() {
    let keys =
        KeyRing::from_json(include_bytes!("../../../../../spec/fixtures/envelope/keys.json"))
            .unwrap();
    let envelope = Envelope::parse(include_bytes!(
        "../../../../../spec/fixtures/envelope/chained-envelope.json"
    ))
    .unwrap();
    let events: Vec<Event> = serde_json::from_slice::<Vec<Value>>(include_bytes!(
        "../../../../../spec/fixtures/envelope/events.json"
    ))
    .unwrap()
    .iter()
    .map(|value| Event::parse(value.to_string().as_bytes()).unwrap())
    .collect();
    assert_eq!(events.len(), 4);
    assert!(verify(&envelope, Some(&events), &keys).is_ok());
    // The code still produces exactly the frozen chain.
    let (built, rebuilt) = support::four_events_with(&keys);
    assert_eq!(built, envelope);
    assert_eq!(rebuilt, events);
    // The last event's hash, from events.json: SHA-256 of the domain and its canonical bytes.
    const SEALED_HASH: &str = "b40b116995ba273ce7ddd5e6b386ff45016777826cb1ade482959297a5171821";
    let mut bytes = b"pressjet-signing-event-v1\0".to_vec();
    bytes.extend(event_canonical(&events[3]));
    assert_eq!(sha256_hex(&bytes), SEALED_HASH);
    assert_eq!(events[3].hash, SEALED_HASH);
    assert_eq!(envelope.head_hash, SEALED_HASH);
}
