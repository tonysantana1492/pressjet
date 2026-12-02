use super::support::{self, accepted, keys, t};
use crate::envelope::chain::{GENESIS, envelope_id, token};
use crate::envelope::rules::{CONSENT, CONSENT_VERSION, open, revoke, view};
use crate::envelope::{
    EffectKind, Envelope, EnvelopeError, EventKind, FieldInput, Instant, Revision, SigningMark,
    Status, prepare_pdf,
};
use crate::limits::Limits;
use crate::stamp::tests::build;

fn revision() -> Revision {
    let pdf = build(0, 1.0, |doc, _| {
        let id = *doc.get_pages().values().next().unwrap();
        let page = doc.get_dictionary_mut(id).unwrap();
        page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
        page.remove(b"CropBox");
    });
    let field = |role: &str, y: f32| FieldInput {
        role: role.into(),
        mark: SigningMark::Signature,
        page: 1,
        x: 50.0,
        y,
        width: 200.0,
        height: 30.0,
    };
    let fields = [field("cliente", 50.0), field("empresa", 120.0)];
    prepare_pdf(&pdf, &fields, [7; 24], &keys(), &Limits::default()).unwrap()
}

fn emails(list: &[&str]) -> Vec<String> {
    list.iter().map(|email| (*email).to_owned()).collect()
}

fn now() -> Instant {
    t("2026-12-02T10:00:00.123Z")
}

fn opened() -> Envelope {
    let both = emails(&["ana@example.test", "luis@example.test"]);
    open(&revision(), &both, None, now(), &keys()).unwrap().envelope
}

fn refused<T: std::fmt::Debug>(result: Result<T, EnvelopeError>) -> EnvelopeError {
    result.unwrap_err()
}

#[test]
fn open_checks_recipients_like_the_pilot() {
    let revision = revision();
    let go = |recipients: &[String], expires: Option<Instant>| {
        refused(open(&revision, recipients, expires, now(), &keys()))
    };
    let many = |count: usize| (0..count).map(|n| format!("s{n}@example.test")).collect::<Vec<_>>();
    for count in [0, 33] {
        let error = go(&many(count), None);
        assert_eq!(error.code(), "signer_count_invalid");
        assert_eq!(error.details().unwrap(), serde_json::json!({"max": 32}));
    }
    let same = emails(&["a@b.test", "A@B.test"]);
    assert_eq!(go(&same, None), EnvelopeError::DistinctRecipientsRequired);
    for bad in ["no-at-sign", "@b.test", "a@", "a@b@c", "a b@c.test"] {
        let two = emails(&[bad, "luis@example.test"]);
        assert_eq!(go(&two, None), EnvelopeError::DistinctRecipientsRequired, "{bad}");
    }
    let three = emails(&["a@b.test", "c@d.test", "e@f.test"]);
    let error = go(&three, None);
    assert_eq!(error, EnvelopeError::RecipientCountMismatch { expected: 2 });
    assert_eq!(error.details().unwrap(), serde_json::json!({"expected": 2}));

    let two = emails(&["a@b.test", "c@d.test"]);
    let mut tampered = revision.clone();
    tampered.pdf_sha256 = "0".repeat(64);
    let error = refused(open(&tampered, &two, None, now(), &keys()));
    assert_eq!(error, EnvelopeError::EnvelopeSealInvalid);
    // The seal is checked before the recipients.
    let error = refused(open(&tampered, &[], None, now(), &keys()));
    assert_eq!(error, EnvelopeError::EnvelopeSealInvalid);

    assert_eq!(go(&two, Some(now())), EnvelopeError::ExpiryInvalid);
    assert_eq!(go(&two, Some(t("2026-12-02T10:00:00.122Z"))), EnvelopeError::ExpiryInvalid);
    let limit = now().plus_days(365).unwrap();
    let after = Instant::from_unix_millis(limit.unix_millis() + 1).unwrap();
    assert_eq!(go(&two, Some(after)), EnvelopeError::ExpiryInvalid);
    assert_eq!(go(&two, Some(now().plus_days(366).unwrap())), EnvelopeError::ExpiryInvalid);
    assert!(open(&revision, &two, Some(limit), now(), &keys()).is_ok());
    let soon = Instant::from_unix_millis(now().unix_millis() + 1).unwrap();
    assert!(open(&revision, &two, Some(soon), now(), &keys()).is_ok());
}

#[test]
fn open_builds_a_sealed_first_version() {
    let revision = revision();
    let both = emails(&["Ana@Example.test", "luis@example.test"]);
    let transition = open(&revision, &both, None, now(), &keys()).unwrap();
    let envelope = &transition.envelope;
    crate::envelope::verify(envelope, Some(&transition.events), &keys()).unwrap();
    assert_eq!(envelope.version, 1);
    assert_eq!(envelope.schema_version, 1);
    assert_eq!(envelope.status, Status::Open);
    assert_eq!(envelope.created_at, now());
    assert_eq!(envelope.expires_at, now().plus_days(7).unwrap());
    assert_eq!(envelope.token_kid, keys().current());
    assert_eq!(envelope.revision, revision);
    assert_eq!(envelope.envelope_id, envelope_id(&revision.id));
    assert!(envelope.final_.is_none() && envelope.voided.is_none());

    assert_eq!(transition.events.len(), 1);
    let event = &transition.events[0];
    assert_eq!((event.seq, event.prev_hash.as_str()), (1, GENESIS));
    assert_eq!(envelope.head_hash, event.hash);
    assert_eq!(event.at, now());
    let ids: Vec<String> = envelope.participants.iter().map(|p| p.id.clone()).collect();
    let kind = EventKind::Opened { revision_id: revision.id.clone(), participant_ids: ids };
    assert_eq!(event.kind, kind);

    let roles: Vec<_> = envelope.participants.iter().map(|p| p.role.as_str()).collect();
    assert_eq!(roles, ["cliente", "empresa"]);
    assert_eq!(envelope.participants[0].email, "Ana@Example.test");
    for (index, participant) in envelope.participants.iter().enumerate() {
        assert_eq!(participant.position as usize, index);
        assert!(participant.decision.is_none() && participant.request_sha256.is_none());
        let issued = token(envelope, participant, &keys()).unwrap();
        assert_eq!(
            participant.token_sha256,
            crate::envelope::canonical::sha256_hex(issued.as_bytes())
        );
    }

    assert_eq!(transition.effects.len(), 1);
    match &transition.effects[0].kind {
        EffectKind::Invite { participant_id, role, email, token: issued } => {
            assert_eq!(participant_id, &envelope.participants[0].id);
            assert_eq!((role.as_str(), email.as_str()), ("cliente", "Ana@Example.test"));
            assert_eq!(issued, &token(envelope, &envelope.participants[0], &keys()).unwrap());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(transition.effects, crate::envelope::effects(envelope, now(), &keys()).unwrap());

    let again = open(&revision, &both, None, t("2026-12-02T11:00:00.000Z"), &keys()).unwrap();
    assert_eq!(again.envelope.envelope_id, envelope.envelope_id);
    assert_eq!(again.envelope.participants[0].id, envelope.participants[0].id);
}

#[test]
fn view_shows_each_signer_their_turn() {
    let mut envelope = opened();
    let keys = keys();
    let first = token(&envelope, &envelope.participants[0], &keys).unwrap();
    let second = token(&envelope, &envelope.participants[1], &keys).unwrap();

    let seen = view(&envelope, &first, now(), &keys).unwrap();
    assert_eq!(seen.status, "open");
    assert_eq!(seen.role, "cliente");
    assert_eq!(seen.revision_id, envelope.revision.id);
    assert_eq!(seen.pdf_sha256, envelope.revision.pdf_sha256);
    assert_eq!(seen.fields, envelope.revision.fields);
    assert_eq!(seen.pages, envelope.revision.pages);
    assert!(seen.decision.is_none() && seen.prior_acceptance.is_none());
    assert_eq!(seen.consent_version, CONSENT_VERSION);
    assert_eq!(seen.consent, CONSENT);
    assert_eq!(CONSENT_VERSION, "pressjet-en-v1");
    assert_eq!(
        CONSENT,
        "I have reviewed this version of the agreement and agree to sign it electronically."
    );

    assert_eq!(refused(view(&envelope, &second, now(), &keys)), EnvelopeError::InvitationInvalid);
    for garbage in ["", "nope", ".", "x.y", &format!("{}.AAAA", envelope.envelope_id)] {
        let error = refused(view(&envelope, garbage, now(), &keys));
        assert_eq!(error, EnvelopeError::InvitationInvalid, "{garbage}");
    }

    support::accepted(&mut envelope, 0, t("2026-12-02T10:05:00.000Z"), &keys);
    let own = view(&envelope, &first, now(), &keys).unwrap();
    assert_eq!(own.decision.as_ref(), envelope.participants[0].decision.as_ref());
    let next = view(&envelope, &second, now(), &keys).unwrap();
    assert_eq!(next.role, "empresa");
    let prior = next.prior_acceptance.unwrap();
    let receipt = envelope.participants[0].decision.as_ref().unwrap();
    assert_eq!(prior.receipt_id, receipt.receipt_id);
    assert_eq!(prior.name, receipt.name);
    assert_eq!(prior.role, "cliente");

    let late = envelope.expires_at;
    assert_eq!(view(&envelope, &second, late, &keys).unwrap().status, "expired");
    let before = Instant::from_unix_millis(late.unix_millis() - 1).unwrap();
    assert_eq!(view(&envelope, &second, before, &keys).unwrap().status, "open");

    accepted(&mut envelope, 1, t("2026-12-02T10:06:00.000Z"), &keys);
    assert_eq!(view(&envelope, &second, late, &keys).unwrap().status, "finalizing");

    let mut tampered = envelope.clone();
    tampered.version += 1;
    assert_eq!(refused(view(&tampered, &first, now(), &keys)), EnvelopeError::EnvelopeSealInvalid);
}

#[test]
fn revoke_only_stops_an_open_envelope() {
    let envelope = opened();
    let at = t("2026-12-02T12:00:00.000Z");
    let transition = revoke(&envelope, at, &keys()).unwrap();
    assert_eq!(transition.envelope.status, Status::Revoked);
    assert_eq!(transition.envelope.version, envelope.version + 1);
    assert!(transition.effects.is_empty());
    assert_eq!(transition.events.len(), 1);
    assert_eq!(transition.events[0].kind, EventKind::Revoked {});
    assert_eq!(transition.events[0].at, at);
    assert_eq!(transition.events[0].prev_hash, envelope.head_hash);
    assert_eq!(transition.envelope.head_hash, transition.events[0].hash);
    crate::envelope::verify(&transition.envelope, None, &keys()).unwrap();

    assert_eq!(refused(revoke(&transition.envelope, at, &keys())), EnvelopeError::EnvelopeClosed);
    assert_eq!(
        refused(revoke(&envelope, envelope.expires_at, &keys())),
        EnvelopeError::EnvelopeExpired
    );
    let mut declined = envelope.clone();
    declined.status = Status::Declined;
    crate::envelope::canonical::seal_envelope(&mut declined, &keys()).unwrap();
    assert_eq!(refused(revoke(&declined, at, &keys())), EnvelopeError::EnvelopeClosed);
    let mut tampered = envelope.clone();
    tampered.version += 1;
    assert_eq!(refused(revoke(&tampered, at, &keys())), EnvelopeError::EnvelopeSealInvalid);
}
