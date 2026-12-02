use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;

use super::support::{keys, keys_rotated, ring_json};
use crate::envelope::keys::Purpose;
use crate::envelope::{EnvelopeError, Instant, KeyRing};
use crate::stamp::StampError;

#[test]
fn instants_read_any_spelling_and_write_one() {
    let a = Instant::parse("2026-12-02T10:00:00.000Z").unwrap();
    for same in
        ["2026-12-02T10:00:00Z", "2026-12-02T10:00:00.000000Z", "2026-12-02T11:00:00.000+01:00"]
    {
        assert_eq!(Instant::parse(same), Some(a), "{same}");
    }
    assert_eq!(a.to_string(), "2026-12-02T10:00:00.000Z");
    assert_eq!(Instant::parse("2026-12-02T10:00:00.0005Z"), None);
    assert_eq!(Instant::parse("2026-12-02 10:00:00"), None);
    assert_eq!(a.plus_days(7).unwrap().to_string(), "2026-12-09T10:00:00.000Z");
}

#[test]
fn instants_keep_their_bounds_and_serialize_as_text() {
    let first = Instant::from_unix_millis(0).unwrap();
    assert_eq!(first.to_string(), "1970-01-01T00:00:00.000Z");
    let last = Instant::parse("9999-12-31T23:59:59.999Z").unwrap();
    assert_eq!(Instant::from_unix_millis(last.unix_millis()), Some(last));
    assert_eq!(Instant::from_unix_millis(-1), None);
    assert_eq!(Instant::from_unix_millis(last.unix_millis() + 1), None);
    assert_eq!(Instant::parse("1969-12-31T23:59:59.999Z"), None);
    assert_eq!(last.plus_days(1), None);
    assert_eq!(first.plus_days(-1), None);
    let text = serde_json::to_string(&first).unwrap();
    assert_eq!(text, "\"1970-01-01T00:00:00.000Z\"");
    assert_eq!(serde_json::from_str::<Instant>(&text).unwrap(), first);
    assert!(serde_json::from_str::<Instant>("\"yesterday\"").is_err());
    assert!(first < last);
}

#[test]
fn key_rings_refuse_bad_files_and_hide_secrets() {
    let ring = keys();
    assert_eq!(ring.current(), "a");
    assert_eq!(keys_rotated().current(), "b");
    let rendered = format!("{ring:?}");
    assert!(rendered.contains('a') && rendered.contains('b'));
    assert!(!rendered.contains(&URL_SAFE_NO_PAD.encode([1u8; 32])));
    assert!(!rendered.contains(&URL_SAFE_NO_PAD.encode([2u8; 32])));

    let good = URL_SAFE_NO_PAD.encode([7u8; 32]);
    let short = URL_SAFE_NO_PAD.encode([7u8; 31]);
    let many = |count: usize| {
        let keys: serde_json::Map<_, _> =
            (0..count).map(|n| (format!("k{n}"), json!(good))).collect();
        json!({"current": "k0", "keys": keys}).to_string().into_bytes()
    };
    let bad: Vec<Vec<u8>> = vec![
        ring_json("c"),
        json!({"current": "a", "keys": {"a": short}}).to_string().into_bytes(),
        json!({"current": "a/b", "keys": {"a/b": good}}).to_string().into_bytes(),
        json!({"current": "", "keys": {"": good}}).to_string().into_bytes(),
        json!({"current": "a", "keys": {}}).to_string().into_bytes(),
        many(33),
        json!({"current": "a", "keys": {"a": good}, "extra": 1}).to_string().into_bytes(),
        json!({"current": "a", "keys": {"a": "not base64!"}}).to_string().into_bytes(),
        b"nonsense".to_vec(),
    ];
    for file in bad {
        let error = KeyRing::from_json(&file).unwrap_err();
        assert_eq!(
            error.code(),
            "signing_keys_not_configured",
            "{}",
            String::from_utf8_lossy(&file)
        );
    }
    assert!(KeyRing::from_json(&many(32)).is_ok());
    let long = "k".repeat(32);
    let file = json!({"current": long, "keys": {long.clone(): good}}).to_string();
    assert!(KeyRing::from_json(file.as_bytes()).is_ok());
    let long = "k".repeat(33);
    let file = json!({"current": long, "keys": {long.clone(): good}}).to_string();
    assert!(KeyRing::from_json(file.as_bytes()).is_err());
}

#[test]
fn subkeys_differ_by_purpose_and_kid() {
    let ring = keys();
    let parts: [&[u8]; 2] = [b"one", b"two"];
    let state = ring.mac("a", Purpose::State, &parts).unwrap();
    let invitation = ring.mac("a", Purpose::Invitation, &parts).unwrap();
    let other = ring.mac("b", Purpose::State, &parts).unwrap();
    assert_ne!(state, invitation);
    assert_ne!(state, other);
    assert_eq!(ring.mac("a", Purpose::State, &parts), Some(state));
    assert_eq!(ring.mac("zzz", Purpose::State, &parts), None);
    // Parts are framed: moving a byte across the boundary changes the MAC.
    let moved: [&[u8]; 2] = [b"on", b"etwo"];
    assert_ne!(ring.mac("a", Purpose::State, &moved), Some(state));
    assert!(ring.verify("a", Purpose::State, &parts, &state));
    assert!(!ring.verify("a", Purpose::Invitation, &parts, &state));
    assert!(!ring.verify("b", Purpose::State, &parts, &state));
    assert!(!ring.verify("zzz", Purpose::State, &parts, &state));
    assert!(!ring.verify("a", Purpose::State, &parts, &state[..31]));
    assert!(!ring.verify("a", Purpose::State, &moved, &state));
}

#[test]
fn codes_and_statuses_match_the_pilot() {
    use EnvelopeError as E;
    let table: Vec<(E, &str, u16)> = vec![
        (E::SignerCountInvalid, "signer_count_invalid", 422),
        (E::DistinctRecipientsRequired, "distinct_recipients_required", 400),
        (E::RecipientCountMismatch { expected: 2 }, "recipient_count_mismatch", 422),
        (E::RevisionHashMismatch, "revision_hash_mismatch", 409),
        (E::EnvelopeClosed, "envelope_closed", 409),
        (E::EnvelopeExpired, "envelope_expired", 409),
        (E::DecisionAlreadyRecorded, "decision_already_recorded", 409),
        (E::WaitingForPreviousSigner, "waiting_for_previous_signer", 409),
        (E::PriorAcceptanceChanged, "prior_acceptance_changed", 409),
        (E::SignatureNameInvalid, "signature_name_invalid", 422),
        (E::SignatureInitialsInvalid, "signature_initials_invalid", 422),
        (E::ConsentRequired, "consent_required", 422),
        (E::DeclineHasSignatureValues, "decline_has_signature_values", 400),
        (E::TemplateChanged, "template_changed", 409),
        (E::IncompatibleTemplate("why".into()), "incompatible_template", 422),
        (E::LayoutInvalid(json!([{"a": 1}])), "layout_invalid", 422),
        (E::PreparedPdfTooLarge, "prepared_pdf_too_large", 422),
        (E::InvalidTemplateSha256, "invalid_template_sha256", 400),
        (E::EnvelopeSealInvalid, "envelope_seal_invalid", 422),
        (E::EnvelopeVersionUnsupported, "envelope_version_unsupported", 422),
        (E::InvitationInvalid, "invitation_invalid", 404),
        (E::SigningKeysNotConfigured, "signing_keys_not_configured", 501),
        (E::SigningNotConfigured, "signing_not_configured", 501),
        (E::SigningFieldInvalid("sig:1".into()), "signing_field_invalid", 422),
        (E::SignatureImageInvalid, "signature_image_invalid", 422),
        (E::SignatureImageMissing, "signature_image_missing", 422),
        (E::ExpiryInvalid, "expiry_invalid", 422),
        (E::VoidReasonInvalid, "void_reason_invalid", 422),
        (E::EventChainBroken { seq: 3 }, "event_chain_broken", 422),
        (E::Document(StampError::SignedPdf), "pdf_already_signed", 422),
        (E::Document(StampError::FormFields), "pdf_has_form_fields", 422),
        (E::Document(StampError::LimitExceeded), "limit_exceeded", 422),
        (E::Document(StampError::InvalidPdf), "invalid_document", 422),
        (E::Document(StampError::InvalidMark), "invalid_document", 422),
        (E::Document(StampError::WriteFailed), "invalid_document", 422),
    ];
    for (error, code, status) in &table {
        assert_eq!(error.code(), *code);
        assert_eq!(error.http_status(), *status, "{code}");
        assert!(!error.to_string().is_empty(), "{code}");
    }
    let details = |error: EnvelopeError| error.details();
    assert_eq!(details(E::SignerCountInvalid), Some(json!({"max": 32})));
    assert_eq!(details(E::RecipientCountMismatch { expected: 2 }), Some(json!({"expected": 2})));
    assert_eq!(details(E::PreparedPdfTooLarge), Some(json!({"maxBytes": 16_777_216})));
    assert_eq!(details(E::IncompatibleTemplate("why".into())), Some(json!("why")));
    assert_eq!(details(E::LayoutInvalid(json!([{"a": 1}]))), Some(json!([{"a": 1}])));
    assert_eq!(details(E::SigningFieldInvalid("sig:1".into())), Some(json!("sig:1")));
    assert_eq!(details(E::EventChainBroken { seq: 3 }), Some(json!({"seq": 3})));
    assert_eq!(details(E::EnvelopeClosed), None);
    assert_eq!(details(E::Document(StampError::SignedPdf)), None);
    let boxed: Box<dyn std::error::Error> = Box::new(E::EnvelopeClosed);
    assert_eq!(boxed.to_string(), E::EnvelopeClosed.to_string());
}

#[test]
fn the_module_reads_no_clock_rng_or_files() {
    let files = [
        include_str!("../../envelope.rs"),
        include_str!("../fields.rs"),
        include_str!("../instant.rs"),
        include_str!("../keys.rs"),
        include_str!("../error.rs"),
    ];
    let banned = [
        "SystemTime",
        "Instant::now",
        "getrandom",
        "std::fs",
        "std::env",
        "TcpStream",
        "thread::spawn",
    ];
    for (index, source) in files.iter().enumerate() {
        // The scan of this very list lives in tests/, which is excluded.
        for word in banned {
            assert!(!source.contains(word), "file {index} mentions {word}");
        }
    }
}
