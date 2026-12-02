use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::json;
use sha2::Sha256;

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
fn key_rings_refuse_duplicate_kids() {
    let one = URL_SAFE_NO_PAD.encode([1u8; 32]);
    let two = URL_SAFE_NO_PAD.encode([2u8; 32]);
    let file = format!(r#"{{"current":"a","keys":{{"a":"{one}","a":"{two}"}}}}"#);
    let error = KeyRing::from_json(file.as_bytes()).unwrap_err();
    assert_eq!(error.code(), "signing_keys_not_configured");
    let file = format!(r#"{{"current":"a","keys":{{"a":"{one}","b":"{two}"}}}}"#);
    assert!(KeyRing::from_json(file.as_bytes()).is_ok());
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
    // Parts are plain concatenation, and the MAC is a plain HMAC with the derived subkey.
    let split: [&[u8]; 2] = [b"ab", b"c"];
    let moved: [&[u8]; 2] = [b"a", b"bc"];
    assert_eq!(ring.mac("a", Purpose::State, &split), ring.mac("a", Purpose::State, &moved));
    let mut subkey = Hmac::<Sha256>::new_from_slice(&[1u8; 32]).unwrap();
    subkey.update(b"pressjet-signing-state-key-v1\0");
    let subkey = subkey.finalize().into_bytes();
    let mut plain = Hmac::<Sha256>::new_from_slice(&subkey).unwrap();
    plain.update(b"abc");
    let plain: [u8; 32] = plain.finalize().into_bytes().into();
    assert_eq!(ring.mac("a", Purpose::State, &split), Some(plain));
    let mut other = Hmac::<Sha256>::new_from_slice(&[1u8; 32]).unwrap();
    other.update(b"pressjet-signing-invitation-key-v1\0");
    let other = other.finalize().into_bytes();
    let mut plain = Hmac::<Sha256>::new_from_slice(&other).unwrap();
    plain.update(b"abc");
    let plain: [u8; 32] = plain.finalize().into_bytes().into();
    assert_eq!(ring.mac("a", Purpose::Invitation, &split), Some(plain));
    assert!(ring.verify("a", Purpose::State, &parts, &state));
    assert!(!ring.verify("a", Purpose::Invitation, &parts, &state));
    assert!(!ring.verify("b", Purpose::State, &parts, &state));
    assert!(!ring.verify("zzz", Purpose::State, &parts, &state));
    assert!(!ring.verify("a", Purpose::State, &parts, &state[..31]));
    assert!(!ring.verify("a", Purpose::State, &[b"one"], &state));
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
        (E::ClockBehind, "clock_behind", 409),
        (E::SigningFailed, "signing_failed", 500),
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
    assert_eq!(
        details(E::Document(StampError::SignedPdf)),
        Some(json!("Stamping needs an unsigned PDF"))
    );
    assert_eq!(details(E::Document(StampError::InvalidPdf)), Some(json!("Invalid PDF")));
    let boxed: Box<dyn std::error::Error> = Box::new(E::EnvelopeClosed);
    assert_eq!(boxed.to_string(), E::EnvelopeClosed.to_string());
}

fn rust_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                rust_files(&path, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn the_module_reads_no_clock_rng_or_files() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/src/envelope");
    let mut files =
        vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src/envelope.rs"))];
    rust_files(std::path::Path::new(root), &mut files);
    assert!(files.len() >= 5, "only {} files found", files.len());
    let banned = [
        "SystemTime",
        "Instant::now",
        "getrandom",
        "std::fs",
        "std::env",
        "TcpStream",
        "thread::spawn",
    ];
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap();
        for word in banned {
            assert!(!source.contains(word), "{} mentions {word}", file.display());
        }
    }
}
