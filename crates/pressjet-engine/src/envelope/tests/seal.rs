use serde_json::Value;

use super::support::{self, Segment};
use crate::envelope::canonical::{
    check_envelope, check_revision, envelope_canonical, revision_canonical, seal_envelope,
    seal_revision, sha256_hex,
};
use crate::envelope::keys::Purpose;
use crate::envelope::{Envelope, KeyRing, Revision};

fn parse_text(text: &str) -> Result<Envelope, crate::envelope::EnvelopeError> {
    Envelope::parse(text.as_bytes())
}

fn samples() -> [Envelope; 2] {
    [support::sample_envelope(), support::full_envelope()]
}

#[test]
fn seal_survives_storage_round_trips() {
    for sealed in samples() {
        let json: Value = serde_json::from_slice(&sealed.to_json()).unwrap();
        for stored in [
            support::reorder_keys(&json),
            support::widen_numbers(&json),
            support::with_trailing_zeros(&json),
            support::floats_for_integers(&json),
            support::respell_instants(&json, "+00:00"),
        ] {
            let back = parse_text(&stored).unwrap();
            assert!(check_envelope(&back, &support::keys()).is_ok(), "{stored}");
            assert_eq!(back, sealed);
        }
        let truncated = support::truncate_instants_to_seconds(&json);
        let back = parse_text(&truncated).unwrap();
        assert_eq!(
            check_envelope(&back, &support::keys()).unwrap_err().code(),
            "envelope_seal_invalid"
        );
    }
}

#[test]
fn integers_accept_whole_floats_only() {
    let json: Value = serde_json::from_slice(&support::sample_envelope().to_json()).unwrap();
    for (pointer, bad) in [
        ("/version", "2.5"),
        ("/version", "-1"),
        ("/version", "-2.0"),
        ("/participants/1/position", "1.5"),
        ("/participants/1/position", "-1"),
        ("/revision/fields/0/page", "1.5"),
        ("/revision/fields/0/page", "-1.0"),
        ("/schemaVersion", "1.5"),
        ("/schemaVersion", "-1"),
    ] {
        let mut text = json.to_string();
        let original = json.pointer(pointer).unwrap().to_string();
        let key = pointer.rsplit('/').next().unwrap();
        text = text.replacen(&format!("\"{key}\":{original}"), &format!("\"{key}\":{bad}"), 1);
        assert!(parse_text(&text).is_err(), "{pointer} {bad}");
    }
    let mut version = json;
    version["schemaVersion"] = serde_json::json!(2.0);
    assert_eq!(
        parse_text(&version.to_string()).unwrap_err().code(),
        "envelope_version_unsupported"
    );
}

#[test]
fn canonical_bytes_are_the_stored_form_without_the_seal() {
    for envelope in samples() {
        let wire = String::from_utf8(envelope.to_json()).unwrap();
        let cut = wire.rfind(",\"seal\":").unwrap();
        let expected = format!("{}}}", &wire[..cut]);
        assert_eq!(String::from_utf8(envelope_canonical(&envelope)).unwrap(), expected);

        let revision = &envelope.revision;
        let wire = String::from_utf8(revision.to_json()).unwrap();
        let cut = wire.rfind(",\"seal\":").unwrap();
        let expected = format!("{}}}", &wire[..cut]);
        assert_eq!(String::from_utf8(revision_canonical(revision)).unwrap(), expected);
    }
}

#[test]
fn f32_values_survive_every_spelling() {
    let sealed = support::sample_envelope();
    let wire = String::from_utf8(sealed.to_json()).unwrap();
    assert!(wire.contains("\"x\":72.1,") && wire.contains("\"y\":0.3,"), "{wire}");
    for spelling in ["72.1", "72.0999984741211", "72.10000"] {
        let text = wire.replace("\"x\":72.1,", &format!("\"x\":{spelling},"));
        assert_eq!(parse_text(&text).unwrap(), sealed, "{spelling}");
    }
    for spelling in ["0.3", "0.30", "0.30000001192092896", "3e-1"] {
        let text = wire.replace("\"y\":0.3,", &format!("\"y\":{spelling},"));
        assert_eq!(parse_text(&text).unwrap(), sealed, "{spelling}");
    }
    // A zero that a store returns as `-0` reads back sealed: the canonical form writes `0.0`.
    let mut zero = support::sample_envelope();
    zero.revision.fields[0].x = 0.0;
    seal_revision(&mut zero.revision, &support::keys()).unwrap();
    seal_envelope(&mut zero, &support::keys()).unwrap();
    let wire = String::from_utf8(zero.to_json()).unwrap();
    assert!(wire.contains("\"x\":0.0,"), "{wire}");
    for spelling in ["0", "0.0", "-0.0", "-0", "0e0", "-0e0"] {
        let text = wire.replacen("\"x\":0.0,", &format!("\"x\":{spelling},"), 1);
        let back = parse_text(&text).unwrap();
        assert_eq!(back, zero, "{spelling}");
        assert!(check_envelope(&back, &support::keys()).is_ok(), "{spelling}");
        assert!(check_revision(&back.revision, &support::keys()).is_ok(), "{spelling}");
        assert_eq!(envelope_canonical(&back), envelope_canonical(&zero), "{spelling}");
    }
}

#[test]
fn any_single_change_breaks_the_seal() {
    for sealed in samples() {
        let json: Value = serde_json::from_slice(&sealed.to_json()).unwrap();
        let paths = support::leaf_paths(&json);
        assert!(paths.len() > 60, "{} leaves", paths.len());
        for path in paths {
            let changed = support::change_leaf(&json, &path);
            let code = match parse_text(&changed.to_string()) {
                Err(error) => error.code(),
                Ok(envelope) => match check_envelope(&envelope, &support::keys()) {
                    Err(error) => error.code(),
                    Ok(()) => panic!("{path:?} did not break the seal"),
                },
            };
            let version = matches!(path.as_slice(), [Segment::Key(key)] if key == "schemaVersion");
            let expected =
                if version { "envelope_version_unsupported" } else { "envelope_seal_invalid" };
            assert_eq!(code, expected, "{path:?}");
        }
    }
}

#[test]
fn unknown_fields_and_versions_are_refused() {
    let json: Value = serde_json::from_slice(&support::sample_envelope().to_json()).unwrap();
    let mut top = json.clone();
    top["tenant"] = "x".into();
    assert_eq!(parse_text(&top.to_string()).unwrap_err().code(), "envelope_seal_invalid");
    let mut inner = json.clone();
    inner["participants"][0]["tenant"] = "x".into();
    assert_eq!(parse_text(&inner.to_string()).unwrap_err().code(), "envelope_seal_invalid");
    let mut field = json.clone();
    field["revision"]["fields"][0]["tenant"] = "x".into();
    assert_eq!(parse_text(&field.to_string()).unwrap_err().code(), "envelope_seal_invalid");
    let mut version = json.clone();
    version["schemaVersion"] = 2.into();
    assert_eq!(
        parse_text(&version.to_string()).unwrap_err().code(),
        "envelope_version_unsupported"
    );
    let mut missing = json;
    missing.as_object_mut().unwrap().remove("schemaVersion");
    assert_eq!(parse_text(&missing.to_string()).unwrap_err().code(), "envelope_seal_invalid");
    assert_eq!(Envelope::parse(b"not json").unwrap_err().code(), "envelope_seal_invalid");
}

fn fixture_keys() -> KeyRing {
    KeyRing::from_json(include_bytes!("../../../../../spec/fixtures/envelope/keys.json")).unwrap()
}

#[test]
fn golden_vectors_pin_the_canonical_form() {
    // The fixture keys are the keys of `support::keys()`.
    assert_eq!(fixture_keys().current(), support::keys().current());
    let sealed = include_str!("../../../../../spec/fixtures/envelope/sealed-envelope.json");
    let sealed = parse_text(sealed).unwrap();
    assert!(check_envelope(&sealed, &fixture_keys()).is_ok());
    assert!(check_revision(&sealed.revision, &fixture_keys()).is_ok());
    // The fixture ring is the ring of `support::keys()`: same MACs for both kids.
    let probe: [&[u8]; 1] = [b"probe"];
    for kid in ["a", "b"] {
        assert_eq!(
            fixture_keys().mac(kid, Purpose::State, &probe),
            support::keys().mac(kid, Purpose::State, &probe)
        );
        assert_eq!(
            fixture_keys().mac(kid, Purpose::Invitation, &probe),
            support::keys().mac(kid, Purpose::Invitation, &probe)
        );
    }

    let vectors: Vec<Value> =
        serde_json::from_str(include_str!("../../../../../spec/fixtures/envelope/vectors.json"))
            .unwrap();
    assert_eq!(vectors.len(), 2);
    assert_eq!(
        sealed,
        parse_text(&vectors[0]["envelope"].to_string()).unwrap(),
        "sealed-envelope.json is the first vector"
    );
    for (vector, expected) in vectors.iter().zip(samples()) {
        assert_eq!(parse_text(&vector["envelope"].to_string()).unwrap(), expected);
    }
    for vector in &vectors {
        let envelope = parse_text(&vector["envelope"].to_string()).unwrap();
        let canonical = envelope_canonical(&envelope);
        assert_eq!(sha256_hex(&canonical), vector["canonicalSha256"].as_str().unwrap());
        let mut again = envelope.clone();
        seal_envelope(&mut again, &fixture_keys()).unwrap();
        let mac = again.seal.mac;
        assert_eq!(mac, vector["mac"].as_str().unwrap());
        assert_eq!(envelope.seal.mac, mac);
        assert!(check_envelope(&envelope, &fixture_keys()).is_ok());
    }
}

#[test]
fn revisions_carry_their_own_seal() {
    let mut revision = support::sample_envelope().revision;
    assert!(check_revision(&revision, &support::keys()).is_ok());
    let round = Revision::parse(&revision.to_json()).unwrap();
    assert_eq!(round, revision);
    revision.pdf_sha256 = "f".repeat(64);
    assert_eq!(
        check_revision(&revision, &support::keys()).unwrap_err().code(),
        "envelope_seal_invalid"
    );
    seal_revision(&mut revision, &support::keys()).unwrap();
    assert!(check_revision(&revision, &support::keys()).is_ok());
}

#[test]
fn seals_follow_the_key_ring() {
    let mut envelope = support::sample_envelope();
    // Sealed with `a`; still verifies when `b` is current, since both are in the ring.
    assert!(check_envelope(&envelope, &support::keys_rotated()).is_ok());
    seal_envelope(&mut envelope, &support::keys_rotated()).unwrap();
    assert_eq!(envelope.seal.kid, "b");
    assert!(check_envelope(&envelope, &support::keys()).is_ok());
    envelope.seal.kid = "zzz".into();
    assert_eq!(
        check_envelope(&envelope, &support::keys()).unwrap_err().code(),
        "envelope_seal_invalid"
    );
}

#[test]
fn the_revision_seal_is_not_the_envelope_seal() {
    let envelope = support::sample_envelope();
    let mut crossed = envelope.clone();
    crossed.seal = envelope.revision.seal.clone();
    assert!(check_envelope(&crossed, &support::keys()).is_err());
}
