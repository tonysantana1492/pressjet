use super::support::{self, keys, t};
use crate::envelope::canonical::sha256_hex;
use crate::envelope::chain::{GENESIS, envelope_id, token};
use crate::envelope::rules::{
    CONSENT, CONSENT_VERSION, ClientFacts, Decided, DecisionImages, DecisionInput, decide, open,
    request_sha256, revoke, view,
};
use crate::envelope::{
    Action, EffectKind, Envelope, EnvelopeError, EventKind, FieldInput, Instant, Revision,
    SigningMark, Status, prepare_pdf,
};
use crate::limits::Limits;
use crate::stamp::tests::{build, png};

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

    support::accept(&mut envelope, 0);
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

    support::accept(&mut envelope, 1);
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

// ---- decide ----

fn later(minutes: i64) -> Instant {
    Instant::from_unix_millis(now().unix_millis() + minutes * 60_000).unwrap()
}

fn go(
    envelope: &Envelope,
    position: usize,
    input: &DecisionInput,
    images: DecisionImages<'_>,
) -> Result<Decided, EnvelopeError> {
    let token = support::token_of(envelope, position);
    decide(envelope, &token, input, &support::client(), images, later(5), &keys())
}

fn plain(
    envelope: &Envelope,
    position: usize,
    input: &DecisionInput,
) -> Result<Decided, EnvelopeError> {
    go(envelope, position, input, DecisionImages::default())
}

fn accept_input(envelope: &Envelope, position: usize) -> DecisionInput {
    support::acceptance(envelope, position)
}

/// Cliente has a signature box and an initials box; empresa has a signature box.
fn with_initials() -> Envelope {
    let field = support::field_input;
    let fields = [
        field("cliente", SigningMark::Signature, 50.0, 200.0),
        field("cliente", SigningMark::Initials, 90.0, 60.0),
        field("empresa", SigningMark::Signature, 130.0, 200.0),
    ];
    let revision =
        prepare_pdf(&support::letter(), &fields, [9; 24], &keys(), &Limits::default()).unwrap();
    support::opened_from(&revision, 2)
}

#[test]
fn decide_checks_the_seal_first() {
    let mut envelope = opened();
    let token = support::token_of(&envelope, 0);
    let input = accept_input(&envelope, 0);
    envelope.version += 1;
    let result = decide(
        &envelope,
        &token,
        &input,
        &support::client(),
        DecisionImages::default(),
        later(1),
        &keys(),
    );
    assert_eq!(refused(result), EnvelopeError::EnvelopeSealInvalid);
}

#[test]
fn decide_names_invitation_invalid() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    for token in ["", "nope", "x.y", &format!("{}.AAAA", envelope.envelope_id)] {
        let result = decide(
            &envelope,
            token,
            &input,
            &support::client(),
            DecisionImages::default(),
            later(1),
            &keys(),
        );
        assert_eq!(refused(result), EnvelopeError::InvitationInvalid, "{token}");
    }
}

#[test]
fn decide_names_decision_already_recorded() {
    let mut envelope = opened();
    support::accept(&mut envelope, 0);
    let mut other = accept_input(&envelope, 0);
    other.prior_acceptance_id = None;
    other.name = Some("Otra Persona".into());
    assert_eq!(refused(plain(&envelope, 0, &other)), EnvelopeError::DecisionAlreadyRecorded);
    let decline = support::declination(&envelope, 0);
    assert_eq!(refused(plain(&envelope, 0, &decline)), EnvelopeError::DecisionAlreadyRecorded);
}

#[test]
fn decide_names_envelope_closed() {
    let envelope = opened();
    let revoked = revoke(&envelope, later(1), &keys()).unwrap().envelope;
    let input = accept_input(&revoked, 0);
    assert_eq!(refused(plain(&revoked, 0, &input)), EnvelopeError::EnvelopeClosed);
    let mut declined = opened();
    support::decline(&mut declined, 0);
    assert_eq!(declined.status, Status::Declined);
    let input = accept_input(&declined, 1);
    assert_eq!(refused(plain(&declined, 1, &input)), EnvelopeError::EnvelopeClosed);
}

#[test]
fn decide_names_envelope_expired() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    let token = support::token_of(&envelope, 0);
    let at = |instant| {
        decide(
            &envelope,
            &token,
            &input,
            &support::client(),
            DecisionImages::default(),
            instant,
            &keys(),
        )
    };
    assert_eq!(refused(at(envelope.expires_at)), EnvelopeError::EnvelopeExpired);
    let before = Instant::from_unix_millis(envelope.expires_at.unix_millis() - 1).unwrap();
    assert!(at(before).is_ok());
}

#[test]
fn decide_names_revision_hash_mismatch() {
    let envelope = opened();
    let mut input = accept_input(&envelope, 0);
    input.revision_id = "other".into();
    assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::RevisionHashMismatch);
    let mut input = accept_input(&envelope, 0);
    input.pdf_sha256 = "0".repeat(64);
    assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::RevisionHashMismatch);
}

#[test]
fn decide_names_waiting_for_previous_signer() {
    let envelope = opened();
    let input = accept_input(&envelope, 1);
    assert_eq!(refused(plain(&envelope, 1, &input)), EnvelopeError::WaitingForPreviousSigner);
}

#[test]
fn decide_names_prior_acceptance_changed() {
    let mut envelope = opened();
    let mut input = accept_input(&envelope, 0);
    input.prior_acceptance_id = Some("x".repeat(32));
    assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::PriorAcceptanceChanged);
    support::accept(&mut envelope, 0);
    let mut input = accept_input(&envelope, 1);
    input.prior_acceptance_id = None;
    assert_eq!(refused(plain(&envelope, 1, &input)), EnvelopeError::PriorAcceptanceChanged);
    input.prior_acceptance_id = Some("x".repeat(32));
    assert_eq!(refused(plain(&envelope, 1, &input)), EnvelopeError::PriorAcceptanceChanged);
}

#[test]
fn decide_names_signature_name_invalid() {
    let envelope = opened();
    let names = [
        None,
        Some(String::new()),
        Some(" Ana".to_owned()),
        Some("Ana\u{7}".to_owned()),
        Some("\u{410}\u{43d}\u{430} \u{420}\u{443}\u{438}\u{441}".to_owned()),
        Some("A".repeat(65)),
        // Fits the 64-character rule but not a 200-point box: 188 / 6.6 = 28 characters.
        Some("A".repeat(29)),
    ];
    for name in names {
        let mut input = accept_input(&envelope, 0);
        input.name = name.clone();
        let error = refused(plain(&envelope, 0, &input));
        assert_eq!(error, EnvelopeError::SignatureNameInvalid, "{name:?}");
    }
    let mut input = accept_input(&envelope, 0);
    input.name = Some("A".repeat(28));
    assert!(plain(&envelope, 0, &input).is_ok());
}

#[test]
fn decide_names_signature_initials_invalid() {
    let envelope = opened();
    let mut input = accept_input(&envelope, 0);
    input.initials = Some("AR".into());
    // A document without initials boxes refuses initials.
    assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::SignatureInitialsInvalid);
    let initials = with_initials();
    for bad in [None, Some("ABCDEFGHIJKLM".to_owned()), Some("\u{410}\u{411}".to_owned())] {
        let mut input = accept_input(&initials, 0);
        input.initials = bad.clone();
        let error = refused(plain(&initials, 0, &input));
        assert_eq!(error, EnvelopeError::SignatureInitialsInvalid, "{bad:?}");
    }
}

#[test]
fn decide_names_signature_image_invalid() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    let fine = png(300, 80, [10, 20, 30, 255]);
    let jpeg = {
        let image = ::image::RgbImage::from_pixel(8, 8, ::image::Rgb([1, 2, 3]));
        let mut bytes = Vec::new();
        image.write_to(&mut std::io::Cursor::new(&mut bytes), ::image::ImageFormat::Jpeg).unwrap();
        bytes
    };
    let huge = png(2001, 600, [0, 0, 0, 255]);
    let big_file = {
        let mut noisy = ::image::RgbaImage::new(400, 400);
        let mut state = 7u32;
        for pixel in noisy.pixels_mut() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *pixel = ::image::Rgba(state.to_le_bytes());
        }
        let mut bytes = Vec::new();
        noisy.write_to(&mut std::io::Cursor::new(&mut bytes), ::image::ImageFormat::Png).unwrap();
        assert!(bytes.len() > 128 * 1024);
        bytes
    };
    for bad in [&jpeg, &huge, &big_file, &Vec::new(), &b"not a png".to_vec()] {
        let images = DecisionImages { signature: Some(bad), initials: None };
        assert_eq!(refused(go(&envelope, 0, &input, images)), EnvelopeError::SignatureImageInvalid);
    }
    let images = DecisionImages { signature: Some(&fine), initials: None };
    assert!(go(&envelope, 0, &input, images).is_ok());

    let initials = with_initials();
    let mut input = accept_input(&initials, 0);
    input.initials = Some("AR".into());
    let images = DecisionImages { signature: None, initials: Some(&jpeg) };
    assert_eq!(refused(go(&initials, 0, &input, images)), EnvelopeError::SignatureImageInvalid);
}

#[test]
fn decide_names_consent_required() {
    let envelope = opened();
    let edits: [fn(&mut DecisionInput); 3] = [
        |input| input.consent = false,
        |input| input.consent_version = None,
        |input| input.consent_version = Some("pressjet-en-v0".into()),
    ];
    for edit in edits {
        let mut input = accept_input(&envelope, 0);
        edit(&mut input);
        assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::ConsentRequired);
    }
}

#[test]
fn decide_names_decline_has_signature_values() {
    let envelope = opened();
    let image = png(300, 80, [0, 0, 0, 255]);
    let edits: [fn(&mut DecisionInput); 4] = [
        |input| input.consent = true,
        |input| input.consent_version = Some(CONSENT_VERSION.into()),
        |input| input.name = Some("Ana Ruiz".into()),
        |input| input.initials = Some("AR".into()),
    ];
    for edit in edits {
        let mut input = support::declination(&envelope, 0);
        edit(&mut input);
        let error = refused(plain(&envelope, 0, &input));
        assert_eq!(error, EnvelopeError::DeclineHasSignatureValues);
    }
    let input = support::declination(&envelope, 0);
    for images in [
        DecisionImages { signature: Some(&image), initials: None },
        DecisionImages { signature: None, initials: Some(&image) },
    ] {
        let error = refused(go(&envelope, 0, &input, images));
        assert_eq!(error, EnvelopeError::DeclineHasSignatureValues);
    }
}

#[test]
fn an_acceptance_is_recorded_in_a_receipt() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    let decided = plain(&envelope, 0, &input).unwrap();
    let transition = decided.transition.unwrap();
    let receipt = &decided.receipt;
    let participant = &envelope.participants[0];
    assert_eq!(receipt.receipt_id, crate::envelope::chain::receipt_id(&participant.id));
    assert_eq!(receipt.action, Action::Accept);
    assert_eq!(receipt.role, "cliente");
    assert_eq!(receipt.envelope_id, envelope.envelope_id);
    assert_eq!(receipt.participant_id, participant.id);
    assert_eq!(receipt.email, participant.email);
    assert_eq!(receipt.name.as_deref(), Some("Ana Ruiz"));
    assert_eq!(receipt.access_method, "invitation-link");
    assert_eq!(receipt.consent.as_deref(), Some(CONSENT));
    assert_eq!(receipt.consent_version.as_deref(), Some(CONSENT_VERSION));
    assert_eq!(receipt.prior_acceptance_id, None);
    assert_eq!(receipt.accepted_at, later(5));
    assert_eq!(receipt.ip_address, Some("203.0.113.9".parse().unwrap()));
    assert_eq!(receipt.ip_address_source.as_deref(), Some("integrator"));
    assert_eq!(receipt.user_agent.as_deref(), Some("Mozilla/5.0"));
    assert!(receipt.initials.is_none() && receipt.signature_image_sha256.is_none());

    let next = &transition.envelope;
    assert_eq!(next.status, Status::Open);
    assert_eq!(next.version, envelope.version + 1);
    assert_eq!(next.participants[0].decision.as_ref(), Some(receipt));
    assert!(next.participants[1].decision.is_none());
    assert_eq!(transition.events.len(), 1);
    let kind = EventKind::Accepted {
        participant_id: participant.id.clone(),
        receipt_id: receipt.receipt_id.clone(),
    };
    assert_eq!(transition.events[0].kind, kind);
    assert_eq!(transition.events[0].at, later(5));
    crate::envelope::verify(next, None, &keys()).unwrap();
    // The next signer is invited.
    assert_eq!(transition.effects.len(), 1);
    match &transition.effects[0].kind {
        EffectKind::Invite { participant_id, .. } => {
            assert_eq!(participant_id, &next.participants[1].id)
        }
        other => panic!("{other:?}"),
    }

    // The second signer carries the first one's receipt id; being last, they finalise.
    let mut envelope = envelope;
    support::accept(&mut envelope, 0);
    let first = envelope.participants[0].decision.clone().unwrap();
    let input = accept_input(&envelope, 1);
    let transition = plain(&envelope, 1, &input).unwrap().transition.unwrap();
    let second = transition.envelope.participants[1].decision.clone().unwrap();
    assert_eq!(second.prior_acceptance_id.as_deref(), Some(first.receipt_id.as_str()));
    assert_eq!(transition.envelope.status, Status::Finalizing);
    assert!(matches!(transition.effects[0].kind, EffectKind::Seal {}));
}

#[test]
fn client_facts_are_trimmed_and_bounded() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    let token = support::token_of(&envelope, 0);
    let receipt = |client: ClientFacts| {
        decide(&envelope, &token, &input, &client, DecisionImages::default(), later(1), &keys())
            .unwrap()
            .receipt
    };
    let facts =
        |ua: Option<&str>| ClientFacts { ip_address: None, user_agent: ua.map(str::to_owned) };
    let none = receipt(facts(None));
    assert!(none.ip_address.is_none() && none.ip_address_source.is_none());
    assert!(none.user_agent.is_none());
    assert!(receipt(facts(Some("  "))).user_agent.is_none());
    assert!(receipt(facts(Some(&"a".repeat(513)))).user_agent.is_none());
    assert_eq!(receipt(facts(Some(&"a".repeat(512)))).user_agent.unwrap().len(), 512);
    assert_eq!(receipt(facts(Some("  Mozilla  "))).user_agent.as_deref(), Some("Mozilla"));
    // Pilot parity: only what `HeaderValue::to_str` accepts, visible ASCII and tabs.
    assert_eq!(receipt(facts(Some("Mozilla\t5.0"))).user_agent.as_deref(), Some("Mozilla\t5.0"));
    assert_eq!(
        receipt(facts(Some(" ~Mozilla/5.0~ "))).user_agent.as_deref(),
        Some("~Mozilla/5.0~")
    );
    for bad in [
        "Mozilla\0",
        "Mozilla\r\nX-Evil: 1",
        "Mozilla\nX",
        "Mozilla\u{1b}[31m",
        "Navigateur/é",
        "Mozilla\u{7f}",
    ] {
        assert!(receipt(facts(Some(bad))).user_agent.is_none(), "{bad:?}");
    }
    let v6 = ClientFacts { ip_address: Some("2001:db8::1".parse().unwrap()), user_agent: None };
    let with_ip = receipt(v6);
    assert_eq!(with_ip.ip_address, Some("2001:db8::1".parse().unwrap()));
    assert_eq!(with_ip.ip_address_source.as_deref(), Some("integrator"));
}

#[test]
fn the_request_hash_follows_the_decision_and_the_images() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    let image = png(300, 80, [5, 5, 5, 255]);
    let images = DecisionImages { signature: Some(&image), initials: None };
    let stored = go(&envelope, 0, &input, images).unwrap().transition.unwrap().envelope;
    let mut bytes = b"pressjet-signing-decision-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&input).unwrap());
    bytes.push(0);
    bytes.extend(sha256_hex(&image).as_bytes());
    bytes.push(0);
    assert_eq!(stored.participants[0].request_sha256.as_deref(), Some(sha256_hex(&bytes).as_str()));
    let json = String::from_utf8(serde_json::to_vec(&input).unwrap()).unwrap();
    assert!(json.starts_with("{\"action\":\"accept\",\"name\":\"Ana Ruiz\",\"revisionId\""));
    assert!(!json.contains("initials") && !json.contains("priorAcceptanceId"));
}

#[test]
fn a_repeated_decision_returns_the_same_receipt() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    let first = plain(&envelope, 0, &input).unwrap();
    let stored = first.transition.unwrap().envelope;
    let token = support::token_of(&stored, 0);
    let elsewhere =
        ClientFacts { ip_address: Some("198.51.100.1".parse().unwrap()), user_agent: None };
    let again =
        decide(&stored, &token, &input, &elsewhere, DecisionImages::default(), later(9), &keys())
            .unwrap();
    assert!(again.transition.is_none());
    assert_eq!(again.receipt, first.receipt);
    // Even once the envelope has expired.
    let expired = decide(
        &stored,
        &token,
        &input,
        &elsewhere,
        DecisionImages::default(),
        stored.expires_at,
        &keys(),
    )
    .unwrap();
    assert!(expired.transition.is_none());
    assert_eq!(expired.receipt, first.receipt);
    // And once the envelope is closed.
    let revoked = revoke(&stored, later(10), &keys()).unwrap().envelope;
    let closed =
        decide(&revoked, &token, &input, &elsewhere, DecisionImages::default(), later(11), &keys())
            .unwrap();
    assert!(closed.transition.is_none());

    let mut changed = input.clone();
    changed.name = Some("Ana Ruiz ".trim_end().to_owned() + "B");
    assert_eq!(refused(plain(&stored, 0, &changed)), EnvelopeError::DecisionAlreadyRecorded);
    // The same decision with an image is another request.
    let image = png(300, 80, [5, 5, 5, 255]);
    let images = DecisionImages { signature: Some(&image), initials: None };
    assert_eq!(refused(go(&stored, 0, &input, images)), EnvelopeError::DecisionAlreadyRecorded);
}

#[test]
fn a_drawn_signature_is_recorded_by_hash() {
    let envelope = opened();
    let mut input = accept_input(&envelope, 0);
    input.name = Some("\u{410}\u{43d}\u{430} \u{420}\u{443}\u{438}\u{441}".into());
    let image = png(300, 80, [10, 20, 30, 255]);
    let images = DecisionImages { signature: Some(&image), initials: None };
    let decided = go(&envelope, 0, &input, images).unwrap();
    assert_eq!(decided.receipt.signature_image_sha256, Some(sha256_hex(&image)));
    assert_eq!(decided.receipt.name, input.name);
    assert!(decided.receipt.initials_image_sha256.is_none());
    assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::SignatureNameInvalid);
    // The name is not painted, so length is the only limit: 64 characters even in a small box.
    let mut long = accept_input(&envelope, 0);
    long.name = Some("A".repeat(64));
    assert!(go(&envelope, 0, &long, images).is_ok());
    long.name = Some("A".repeat(65));
    assert_eq!(refused(go(&envelope, 0, &long, images)), EnvelopeError::SignatureNameInvalid);
    // Control characters and invisible format characters (bidi overrides, zero-width spaces).
    for bad in [
        " Ana",
        "Ana ",
        "",
        "A\nB",
        "Ana\u{202e}ziuR",
        "Ana Ruiz\u{200b}",
        "\u{feff}Ana",
        "A\u{ad}na",
        "Ana\u{2066}",
        "Ana\u{e0041}",
    ] {
        long.name = Some(bad.into());
        assert_eq!(refused(go(&envelope, 0, &long, images)), EnvelopeError::SignatureNameInvalid);
    }
    long.name = None;
    assert_eq!(refused(go(&envelope, 0, &long, images)), EnvelopeError::SignatureNameInvalid);
}

#[test]
fn initials_follow_the_document() {
    let envelope = with_initials();
    let image = png(120, 60, [0, 0, 0, 255]);
    let drawn = DecisionImages { signature: None, initials: Some(&image) };
    let mut input = accept_input(&envelope, 0);
    assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::SignatureInitialsInvalid);
    // An image alone is enough.
    let decided = go(&envelope, 0, &input, drawn).unwrap();
    assert_eq!(decided.receipt.initials_image_sha256, Some(sha256_hex(&image)));
    assert!(decided.receipt.initials.is_none());
    // Text alone is enough, and both are recorded.
    input.initials = Some("AR".into());
    let typed = plain(&envelope, 0, &input).unwrap();
    assert_eq!(typed.receipt.initials.as_deref(), Some("AR"));
    let both = go(&envelope, 0, &input, drawn).unwrap();
    assert_eq!(both.receipt.initials.as_deref(), Some("AR"));
    assert_eq!(both.receipt.initials_image_sha256, Some(sha256_hex(&image)));
    // With an image the text need not fit the box (60 wide), but must be valid and short.
    input.initials = Some("ABCDEFGHIJ".into());
    assert!(go(&envelope, 0, &input, drawn).is_ok());
    assert_eq!(refused(plain(&envelope, 0, &input)), EnvelopeError::SignatureInitialsInvalid);
    for bad in ["ABCDEFGHIJKLM", "\u{410}", " A", ""] {
        input.initials = Some(bad.into());
        assert_eq!(
            refused(go(&envelope, 0, &input, drawn)),
            EnvelopeError::SignatureInitialsInvalid,
            "{bad:?}"
        );
    }
    // A signer without initials boxes may not send initials, as text or as an image.
    let mut input = accept_input(&envelope, 0);
    let mut second = envelope.clone();
    support::decide_for(&mut second, 0, &{
        input.initials = Some("AR".into());
        input.clone()
    })
    .unwrap();
    let mut input = accept_input(&second, 1);
    assert!(plain(&second, 1, &input).is_ok());
    input.initials = Some("AR".into());
    assert_eq!(refused(plain(&second, 1, &input)), EnvelopeError::SignatureInitialsInvalid);
    input.initials = None;
    assert_eq!(refused(go(&second, 1, &input, drawn)), EnvelopeError::SignatureInitialsInvalid);
}

#[test]
fn declines_carry_no_signature_values() {
    let envelope = opened();
    let input = support::declination(&envelope, 0);
    let decided = plain(&envelope, 0, &input).unwrap();
    let receipt = &decided.receipt;
    assert_eq!(receipt.action, Action::Decline);
    assert!(receipt.name.is_none() && receipt.initials.is_none());
    assert!(receipt.consent.is_none() && receipt.consent_version.is_none());
    assert!(receipt.ip_address.is_none() && receipt.ip_address_source.is_none());
    assert!(receipt.user_agent.is_none());
    assert!(receipt.signature_image_sha256.is_none() && receipt.initials_image_sha256.is_none());
    assert_eq!(receipt.prior_acceptance_id, None);
    let transition = decided.transition.unwrap();
    assert_eq!(transition.envelope.status, Status::Declined);
    assert!(matches!(transition.events[0].kind, EventKind::Declined { .. }));
    assert!(transition.effects.is_empty());

    let mut envelope = envelope;
    support::accept(&mut envelope, 0);
    let input = support::declination(&envelope, 1);
    let decided = plain(&envelope, 1, &input).unwrap();
    let first = envelope.participants[0].decision.as_ref().unwrap();
    assert_eq!(decided.receipt.prior_acceptance_id.as_deref(), Some(first.receipt_id.as_str()));
    assert_eq!(decided.transition.unwrap().envelope.status, Status::Declined);
}

#[test]
fn view_after_a_decline_hides_the_next_signer_and_shows_final_statuses() {
    let mut declined = opened();
    support::decline(&mut declined, 0);
    let first = support::token_of(&declined, 0);
    let second = support::token_of(&declined, 1);
    assert_eq!(refused(view(&declined, &second, now(), &keys())), EnvelopeError::InvitationInvalid);
    let own = view(&declined, &first, now(), &keys()).unwrap();
    assert_eq!(own.status, "declined");
    assert_eq!(own.decision.unwrap().action, Action::Decline);

    let mut open_one = opened();
    support::accept(&mut open_one, 0);
    let revoked = revoke(&open_one, later(20), &keys()).unwrap().envelope;
    let next = support::token_of(&revoked, 1);
    assert_eq!(view(&revoked, &next, later(21), &keys()).unwrap().status, "revoked");
    // A second signer who declined still sees the first signer's acceptance they answered.
    let mut second_declined = opened();
    support::accept(&mut second_declined, 0);
    support::decline(&mut second_declined, 1);
    let token = support::token_of(&second_declined, 1);
    let seen = view(&second_declined, &token, later(30), &keys()).unwrap();
    assert_eq!(seen.status, "declined");
    assert!(seen.prior_acceptance.is_some());
}

#[test]
fn decide_names_clock_behind() {
    let envelope = opened();
    let input = accept_input(&envelope, 0);
    let token = support::token_of(&envelope, 0);
    let at = |instant| {
        decide(
            &envelope,
            &token,
            &input,
            &support::client(),
            DecisionImages::default(),
            instant,
            &keys(),
        )
    };
    let before = Instant::from_unix_millis(envelope.created_at.unix_millis() - 1).unwrap();
    assert_eq!(refused(at(before)), EnvelopeError::ClockBehind);
    assert!(at(envelope.created_at).is_ok());

    // After the first acceptance at `later(5)`, the second signer cannot decide before it.
    let stored = plain(&envelope, 0, &input).unwrap().transition.unwrap().envelope;
    let second = accept_input(&stored, 1);
    let token = support::token_of(&stored, 1);
    let decide_at = |instant| {
        decide(
            &stored,
            &token,
            &second,
            &support::client(),
            DecisionImages::default(),
            instant,
            &keys(),
        )
    };
    assert_eq!(refused(decide_at(later(4))), EnvelopeError::ClockBehind);
    assert!(decide_at(later(5)).is_ok());
    // An identical repeat still answers its receipt, whatever the clock says.
    let first = support::token_of(&stored, 0);
    let repeat = decide(
        &stored,
        &first,
        &input,
        &support::client(),
        DecisionImages::default(),
        envelope.created_at,
        &keys(),
    )
    .unwrap();
    assert!(repeat.transition.is_none());
    // A different decision from the same signer at a past instant is behind first.
    let mut changed = input.clone();
    changed.name = Some("Ana B".into());
    let other = decide(
        &stored,
        &first,
        &changed,
        &support::client(),
        DecisionImages::default(),
        later(4),
        &keys(),
    );
    assert_eq!(refused(other), EnvelopeError::ClockBehind);
}

#[test]
fn revoke_names_clock_behind() {
    let mut envelope = opened();
    let before = Instant::from_unix_millis(envelope.created_at.unix_millis() - 1).unwrap();
    assert_eq!(refused(revoke(&envelope, before, &keys())), EnvelopeError::ClockBehind);
    support::accept(&mut envelope, 0);
    let accepted_at = envelope.participants[0].decision.as_ref().unwrap().accepted_at;
    let before = Instant::from_unix_millis(accepted_at.unix_millis() - 1).unwrap();
    assert_eq!(refused(revoke(&envelope, before, &keys())), EnvelopeError::ClockBehind);
    assert!(revoke(&envelope, accepted_at, &keys()).is_ok());
}

#[test]
fn the_request_hash_is_pinned() {
    let input = DecisionInput {
        action: Action::Accept,
        name: Some("Ana Ruiz".into()),
        initials: Some("AR".into()),
        revision_id: "Jm3cJm3cJm3cJm3cJm3cJm3cJm3cJm3c".into(),
        pdf_sha256: "2".repeat(64),
        prior_acceptance_id: Some("r".repeat(32)),
        consent_version: Some(CONSENT_VERSION.into()),
        consent: true,
    };
    let image: &[u8] = b"drawn signature";
    let images = DecisionImages { signature: Some(image), initials: None };
    // Computed outside Rust from the documented formula:
    //   SHA-256("pressjet-signing-decision-v1\0"
    //     || {"action":"accept","name":"Ana Ruiz","initials":"AR","revisionId":"Jm3c…",
    //         "pdfSha256":"22…","priorAcceptanceId":"rr…","consentVersion":"pressjet-en-v1",
    //         "consent":true}
    //     || "\0" || "dd72b519…" (hex SHA-256 of the image) || "\0" || "")
    assert_eq!(
        sha256_hex(image),
        "dd72b519d0674f92a3888efc44d3644140b453fdbe558d6bc3399d6589d7109c"
    );
    assert_eq!(
        request_sha256(&input, &images),
        "8fe57982cf8bd0d962d64f9bac756bec9d18df70ecc63fff25213906fe993615"
    );
}

use crate::envelope::rules::{DecisionContext, check_decision, check_recipients};

#[test]
fn check_recipients_names_each_refusal() {
    let many = |count: usize| (0..count).map(|n| format!("s{n}@example.test")).collect::<Vec<_>>();
    for count in [0, 33] {
        let error = refused(check_recipients(&many(count), 2));
        assert_eq!(error, EnvelopeError::SignerCountInvalid, "{count}");
    }
    let same = emails(&["a@b.test", "A@B.test"]);
    assert_eq!(refused(check_recipients(&same, 2)), EnvelopeError::DistinctRecipientsRequired);
    let no_at = emails(&["no-at-sign", "luis@example.test"]);
    assert_eq!(refused(check_recipients(&no_at, 2)), EnvelopeError::DistinctRecipientsRequired);
    let long = format!("{}@b.test", "a".repeat(255 - "@b.test".len()));
    assert_eq!(long.len(), 255);
    let too_long = vec![long, "luis@example.test".to_owned()];
    assert_eq!(refused(check_recipients(&too_long, 2)), EnvelopeError::DistinctRecipientsRequired);
    let three = emails(&["a@b.test", "c@d.test", "e@f.test"]);
    assert_eq!(
        refused(check_recipients(&three, 2)),
        EnvelopeError::RecipientCountMismatch { expected: 2 }
    );
    let two = emails(&["a@b.test", "c@d.test"]);
    assert_eq!(check_recipients(&two, 2), Ok(()));
}

fn context<'a>(
    envelope: &'a Envelope,
    position: usize,
    prior: Option<&'a str>,
) -> DecisionContext<'a> {
    DecisionContext {
        fields: &envelope.revision.fields,
        role: &envelope.participants[position].role,
        revision_id: &envelope.revision.id,
        pdf_sha256: &envelope.revision.pdf_sha256,
        position,
        prior_acceptance_id: prior,
    }
}

#[test]
fn check_decision_follows_the_decide_order() {
    let envelope = opened();
    let none = DecisionImages::default();
    let prior = "p".repeat(32);

    let mut input = accept_input(&envelope, 0);
    input.revision_id = "x".repeat(32);
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &none)),
        EnvelopeError::RevisionHashMismatch
    );
    let mut input = accept_input(&envelope, 0);
    input.pdf_sha256 = "0".repeat(64);
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &none)),
        EnvelopeError::RevisionHashMismatch
    );

    // The second signer with no accepted predecessor waits.
    let mut input = accept_input(&envelope, 1);
    input.prior_acceptance_id = Some(prior.clone());
    assert_eq!(
        refused(check_decision(&context(&envelope, 1, None), &input, &none)),
        EnvelopeError::WaitingForPreviousSigner
    );
    // A wrong or missing prior id is a change.
    for wrong in [None, Some("q".repeat(32))] {
        let mut input = accept_input(&envelope, 1);
        input.prior_acceptance_id = wrong;
        assert_eq!(
            refused(check_decision(&context(&envelope, 1, Some(&prior)), &input, &none)),
            EnvelopeError::PriorAcceptanceChanged
        );
    }
    let mut first = accept_input(&envelope, 0);
    first.prior_acceptance_id = Some(prior.clone());
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &first, &none)),
        EnvelopeError::PriorAcceptanceChanged
    );

    let mut input = accept_input(&envelope, 0);
    input.name = None;
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &none)),
        EnvelopeError::SignatureNameInvalid
    );
    let initials = with_initials();
    let mut input = accept_input(&initials, 0);
    input.initials = None;
    assert_eq!(
        refused(check_decision(&context(&initials, 0, None), &input, &none)),
        EnvelopeError::SignatureInitialsInvalid
    );
    let mut input = accept_input(&envelope, 0);
    input.name = Some("Ana Ruiz".into());
    let bad = DecisionImages { signature: Some(b"not a png"), initials: None };
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &bad)),
        EnvelopeError::SignatureImageInvalid
    );
    let mut input = accept_input(&envelope, 0);
    input.consent = false;
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &none)),
        EnvelopeError::ConsentRequired
    );
    let mut input = support::declination(&envelope, 0);
    input.name = Some("Ana Ruiz".into());
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &none)),
        EnvelopeError::DeclineHasSignatureValues
    );

    // Combined: a wrong revision and an out-of-turn signer answer the revision first.
    let mut input = accept_input(&envelope, 1);
    input.revision_id = "x".repeat(32);
    assert_eq!(
        refused(check_decision(&context(&envelope, 1, None), &input, &none)),
        EnvelopeError::RevisionHashMismatch
    );
    // Waiting comes before the prior check, which comes before the acceptance checks.
    let mut input = accept_input(&envelope, 1);
    input.name = None;
    input.prior_acceptance_id = Some("q".repeat(32));
    assert_eq!(
        refused(check_decision(&context(&envelope, 1, None), &input, &none)),
        EnvelopeError::WaitingForPreviousSigner
    );
    assert_eq!(
        refused(check_decision(&context(&envelope, 1, Some(&prior)), &input, &none)),
        EnvelopeError::PriorAcceptanceChanged
    );
}

#[test]
fn check_decision_accepts_what_decide_accepts() {
    let envelope = opened();
    let none = DecisionImages::default();
    let typed = accept_input(&envelope, 0);
    assert_eq!(check_decision(&context(&envelope, 0, None), &typed, &none), Ok(()));

    let drawn =
        DecisionImages { signature: Some(&png(300, 80, [10, 20, 30, 255])), initials: None };
    assert_eq!(check_decision(&context(&envelope, 0, None), &typed, &drawn), Ok(()));

    let prior = "p".repeat(32);
    let mut second = accept_input(&envelope, 1);
    second.prior_acceptance_id = Some(prior.clone());
    assert_eq!(check_decision(&context(&envelope, 1, Some(&prior)), &second, &none), Ok(()));

    let decline = support::declination(&envelope, 0);
    assert_eq!(check_decision(&context(&envelope, 0, None), &decline, &none), Ok(()));
}

#[test]
fn the_first_refused_box_names_the_error() {
    let envelope = with_initials();
    let none = DecisionImages::default();
    let mut input = accept_input(&envelope, 0);
    input.name = Some("\u{3a9}".into());
    input.initials = Some("ABCDEFGHIJ".into());
    input.consent = false;
    // Cliente's signature box comes first, then the initials box.
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &none)),
        EnvelopeError::SignatureNameInvalid
    );
    // With the initials box first, as in a document initialled before it is signed, the
    // initials are refused first, as the pilot answers.
    let mut fields = envelope.revision.fields.clone();
    fields.swap(0, 1);
    assert_eq!(fields[0].mark, SigningMark::Initials);
    let swapped = DecisionContext { fields: &fields, ..context(&envelope, 0, None) };
    assert_eq!(
        refused(check_decision(&swapped, &input, &none)),
        EnvelopeError::SignatureInitialsInvalid
    );
    // Bad name with good initials names the name.
    input.initials = Some("AR".into());
    assert_eq!(
        refused(check_decision(&swapped, &input, &none)),
        EnvelopeError::SignatureNameInvalid
    );
    input.name = Some("Ana Ruiz".into());
    assert_eq!(refused(check_decision(&swapped, &input, &none)), EnvelopeError::ConsentRequired);
    // In signature-first order, a good name with bad initials names the initials.
    input.initials = Some("".into());
    assert_eq!(
        refused(check_decision(&context(&envelope, 0, None), &input, &none)),
        EnvelopeError::SignatureInitialsInvalid
    );
}
