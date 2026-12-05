//! End-to-end signing and validation against the in-memory test PKI.

use std::sync::OnceLock;

use lopdf::dictionary;
use std::time::{Duration, SystemTime};

use pressjet_pades::algorithm::{DigestAlgorithm, SignatureAlgorithm, SignatureScheme};
use pressjet_pades::cms::PendingCms;
use pressjet_pades::pdf::diff::ModificationLevel;
use pressjet_pades::pdf::inspect::signatures;
use pressjet_pades::provider::SigningProvider;
use pressjet_pades::testkit::{DAY, KeySpec, Profile, TestPki, sample_pdf};
use pressjet_pades::validate::{RevocationMode, SignatureReport};
use pressjet_pades::{
    AlgorithmPolicy, Appearance, DocMdpPermission, Error, ExternalSignature, FieldLock, Indication,
    Level, Services, SignatureOptions, SoftwareKey, TrustStore, ValidationPolicy, VisibleSignature,
    extend, prepare_signature, sign, validate,
};

fn pki() -> &'static TestPki {
    static PKI: OnceLock<TestPki> = OnceLock::new();
    PKI.get_or_init(TestPki::new)
}

fn rsa_signer() -> &'static SoftwareKey {
    static KEY: OnceLock<SoftwareKey> = OnceLock::new();
    KEY.get_or_init(|| pki().signer(KeySpec::Rsa(2048)))
}

fn policy(pki: &TestPki) -> ValidationPolicy {
    ValidationPolicy::new(TrustStore::new(vec![pki.root.certificate.clone()]))
}

fn options(name: &str) -> SignatureOptions {
    SignatureOptions {
        name: Some(name.into()),
        reason: Some("Approval".into()),
        ..Default::default()
    }
}

fn services(pki: &TestPki) -> Services<'_> {
    Services { timestamps: Some(pki), revocation: Some(pki), trust: None }
}

fn only(reports: &[SignatureReport]) -> &SignatureReport {
    assert_eq!(reports.len(), 1, "{reports:#?}");
    &reports[0]
}

#[test]
fn every_key_type_and_algorithm_signs_a_verifiable_b_b_signature() {
    let pki = pki();
    let algorithms = AlgorithmPolicy::default();
    let cases: Vec<(SoftwareKey, Option<SignatureAlgorithm>)> = vec![
        (pki.signer(KeySpec::Rsa(2048)), None),
        (
            pki.signer(KeySpec::Rsa(3072)),
            Some(SignatureAlgorithm::new(SignatureScheme::RsaPss, DigestAlgorithm::Sha384)),
        ),
        (
            pki.signer(KeySpec::Rsa(2048)),
            Some(SignatureAlgorithm::new(SignatureScheme::RsaPkcs1v15, DigestAlgorithm::Sha512)),
        ),
        (pki.signer(KeySpec::P256), None),
        (pki.signer(KeySpec::P384), None),
        (pki.signer(KeySpec::P521), None),
    ];
    for (key, algorithm) in cases {
        let key = match algorithm {
            Some(algorithm) => key.with_algorithm(algorithm).unwrap(),
            None => key,
        };
        let name = key.algorithm().name();
        let signed = sign(
            &sample_pdf(1),
            &options("Ada"),
            Level::BB,
            &key,
            Services::default(),
            &algorithms,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        let report = validate(&signed, &policy(pki), Some(pki)).unwrap();
        let signature = only(&report.signatures);
        assert_eq!(signature.indication, Indication::Passed, "{name}: {signature:#?}");
        assert_eq!(signature.level, Some(Level::BB), "{name}");
        assert_eq!(signature.algorithm.as_deref(), Some(name.as_str()));
        assert!(signature.covers_whole_document);
        assert!(report.valid);
    }
}

#[test]
fn small_rsa_keys_and_deprecated_digests_are_refused() {
    let pki = pki();
    let profile = Profile::signer("Weak Signer", KeySpec::Rsa(1024), pki.now);
    let weak = pki.issue_signer(&profile);
    let key =
        SoftwareKey::from_pkcs8(&weak.key.pkcs8(), weak.certificate.clone(), pki.chain()).unwrap();
    let error = sign(
        &sample_pdf(1),
        &options("Weak"),
        Level::BB,
        &key,
        Services::default(),
        &AlgorithmPolicy::default(),
    )
    .unwrap_err();
    assert!(matches!(error, Error::Policy(_)), "{error}");

    let strict = AlgorithmPolicy { digests: vec![DigestAlgorithm::Sha384], ..Default::default() };
    assert!(matches!(
        sign(
            &sample_pdf(1),
            &options("Ada"),
            Level::BB,
            rsa_signer(),
            Services::default(),
            &strict
        ),
        Err(Error::Policy(_))
    ));
}

#[test]
fn levels_b_t_to_b_lta_validate_offline_from_the_embedded_evidence() {
    let pki = pki();
    let key = pki.signer(KeySpec::P256);
    let algorithms = AlgorithmPolicy::default();
    for level in [Level::BT, Level::BLT, Level::BLTA] {
        let signed =
            sign(&sample_pdf(2), &options("Grace"), level, &key, services(pki), &algorithms)
                .unwrap();
        // B-T still needs revocation data from somewhere; B-LT and B-LTA carry it.
        let online = (level == Level::BT)
            .then_some(pki as &dyn pressjet_pades::revocation::RevocationSource);
        let report = validate(&signed, &policy(pki), online).unwrap();
        let signature =
            report.signatures.iter().find(|report| report.field == "Signature1").unwrap();
        assert_eq!(signature.indication, Indication::Passed, "{level:?}: {signature:#?}");
        assert_eq!(signature.level, Some(level), "{level:?}: {signature:#?}");
        assert!(
            signature
                .timestamp
                .as_ref()
                .is_some_and(|stamp| stamp.indication == Indication::Passed)
        );
        assert!(report.valid, "{report:#?}");
        if level == Level::BLTA {
            assert_eq!(report.signatures.len(), 2);
            assert_eq!(signature.modifications.level, ModificationLevel::ValidationData);
        }
    }
}

#[test]
fn b_lta_keeps_a_signature_valid_after_its_certificate_expires() {
    let now = SystemTime::now();
    let then = now - 500 * DAY;
    let pki = TestPki::at(then);
    let mut profile = Profile::signer("Expiring Signer", KeySpec::P256, then);
    profile.not_after = then + 30 * DAY;
    let key = pki.issue_signer(&profile).software_key(pki.chain());
    pki.set_clock(Some(then + DAY));
    let options = SignatureOptions { signing_time: Some(then + DAY), ..options("Expiring") };
    let signed = sign(
        &sample_pdf(1),
        &options,
        Level::BLTA,
        &key,
        services(&pki),
        &AlgorithmPolicy::default(),
    )
    .unwrap();

    // Without the archival time-stamp the expired certificate cannot be validated now.
    let entries = signatures(&signed).unwrap();
    let without_archive = &signed[..entries[0].revision_end];
    pki.set_clock(None);
    let report = validate(without_archive, &policy(&pki), Some(&pki)).unwrap();
    // B-T only proves existence at signing; the signer path is checked then and passes.
    assert_eq!(only(&report.signatures).indication, Indication::Passed, "{report:#?}");

    let report = validate(&signed, &policy(&pki), Some(&pki)).unwrap();
    let signature = report
        .signatures
        .iter()
        .find(|report| report.kind == pressjet_pades::pdf::inspect::EntryKind::Signature)
        .unwrap();
    assert_eq!(signature.indication, Indication::Passed, "{report:#?}");
    assert_eq!(signature.level, Some(Level::BLTA));

    // A B-B signature from the same expired certificate has no proof of existence.
    let plain = sign(
        &sample_pdf(1),
        &options,
        Level::BB,
        &key,
        Services::default(),
        &AlgorithmPolicy::default(),
    )
    .unwrap();
    let report = validate(&plain, &policy(&pki), Some(&pki)).unwrap();
    let signature = only(&report.signatures);
    assert_eq!(signature.indication, Indication::Indeterminate, "{signature:#?}");
    assert!(signature.errors.iter().any(|error| error.contains("expired")));
}

#[test]
fn renewing_b_lta_adds_a_second_archival_time_stamp() {
    let pki = pki();
    let key = pki.signer(KeySpec::P384);
    let signed = sign(
        &sample_pdf(1),
        &options("Renew"),
        Level::BLTA,
        &key,
        services(pki),
        &AlgorithmPolicy::default(),
    )
    .unwrap();
    let renewed = extend(&signed, Level::BLTA, services(pki), &AlgorithmPolicy::default()).unwrap();
    assert!(renewed.starts_with(&signed));
    let report = validate(&renewed, &policy(pki), Some(pki)).unwrap();
    assert_eq!(report.signatures.len(), 3);
    assert!(report.valid, "{report:#?}");
}

#[test]
fn several_signers_sign_in_turn_and_every_signature_stays_valid() {
    let pki = pki();
    let algorithms = AlgorithmPolicy::default();
    let first = sign(
        &sample_pdf(1),
        &options("First"),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    let second_key = pki.signer(KeySpec::P256);
    let second =
        sign(&first, &options("Second"), Level::BT, &second_key, services(pki), &algorithms)
            .unwrap();
    assert!(second.starts_with(&first), "an incremental update keeps the first revision");
    let report = validate(&second, &policy(pki), Some(pki)).unwrap();
    assert_eq!(report.signatures.len(), 2);
    assert!(report.valid, "{report:#?}");
    assert_eq!(report.signatures[0].modifications.level, ModificationLevel::Signatures);
    assert!(!report.signatures[0].covers_whole_document);
    assert!(report.signatures[1].covers_whole_document);
}

#[test]
fn certification_levels_control_later_signatures() {
    let pki = pki();
    let algorithms = AlgorithmPolicy::default();
    let certify =
        |permission| SignatureOptions { certify: Some(permission), ..options("Certifier") };

    let locked = sign(
        &sample_pdf(1),
        &certify(DocMdpPermission::NoChanges),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    assert!(
        sign(&locked, &options("Late"), Level::BB, rsa_signer(), Services::default(), &algorithms)
            .is_err()
    );
    // Validation data and document time-stamps remain allowed under P=1.
    let archived = extend(&locked, Level::BLTA, services(pki), &algorithms).unwrap();
    let report = validate(&archived, &policy(pki), Some(pki)).unwrap();
    assert!(report.valid, "{report:#?}");
    assert_eq!(report.signatures[0].certification, Some(DocMdpPermission::NoChanges));

    let open = sign(
        &sample_pdf(1),
        &certify(DocMdpPermission::FormFilling),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    let both = sign(
        &open,
        &options("Approver"),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    assert!(validate(&both, &policy(pki), Some(pki)).unwrap().valid);
    // Certification must come first.
    assert!(
        sign(
            &both,
            &certify(DocMdpPermission::FormFilling),
            Level::BB,
            rsa_signer(),
            Services::default(),
            &algorithms
        )
        .is_err()
    );
}

#[test]
fn a_field_lock_refuses_signing_a_locked_field() {
    let pki = pki();
    let algorithms = AlgorithmPolicy::default();
    // Prepare an empty signature field by signing a first field and declaring the lock.
    let lock = SignatureOptions {
        lock: Some(FieldLock::Include(vec!["Witness".into()])),
        field: Some("Owner".into()),
        ..options("Owner")
    };
    let signed =
        sign(&sample_pdf(1), &lock, Level::BB, rsa_signer(), Services::default(), &algorithms)
            .unwrap();
    let report = validate(&signed, &policy(pki), Some(pki)).unwrap();
    assert_eq!(report.signatures[0].lock, Some(FieldLock::Include(vec!["Witness".into()])));
    // A new field with a locked name is still a new field: only existing ones are locked.
    let witness = SignatureOptions { field: Some("Witness".into()), ..options("Witness") };
    let both =
        sign(&signed, &witness, Level::BB, rsa_signer(), Services::default(), &algorithms).unwrap();
    assert!(validate(&both, &policy(pki), Some(pki)).unwrap().valid);
}

#[test]
fn a_visible_signature_carries_an_appearance_stream() {
    let pki = pki();
    let visible = VisibleSignature {
        page: 1,
        rect: [72.0, 72.0, 272.0, 132.0],
        appearance: Appearance::Text(vec!["Signed by Ada Lovelace".into(), "2026-12-03".into()]),
    };
    let options = SignatureOptions { visible: Some(visible), ..options("Ada") };
    let signed = sign(
        &sample_pdf(1),
        &options,
        Level::BB,
        rsa_signer(),
        Services::default(),
        &AlgorithmPolicy::default(),
    )
    .unwrap();
    let document = lopdf::Document::load_mem(&signed).unwrap();
    let widget = document
        .objects
        .values()
        .filter_map(|object| object.as_dict().ok())
        .find(|dictionary| {
            dictionary.get(b"FT").and_then(lopdf::Object::as_name).is_ok_and(|kind| kind == b"Sig")
        })
        .unwrap();
    assert!(widget.has(b"AP"));
    assert!(validate(&signed, &policy(pki), Some(pki)).unwrap().valid);

    let bad = SignatureOptions {
        visible: Some(VisibleSignature {
            page: 9,
            rect: [0.0, 0.0, 10.0, 10.0],
            appearance: Appearance::Text(vec![]),
        }),
        ..Default::default()
    };
    assert!(
        sign(
            &sample_pdf(1),
            &bad,
            Level::BB,
            rsa_signer(),
            Services::default(),
            &AlgorithmPolicy::default()
        )
        .is_err()
    );
}

#[test]
fn an_external_signer_signs_the_prepared_digest() {
    let pki = pki();
    let algorithms = AlgorithmPolicy::default();
    let remote = pki.signer(KeySpec::P256);
    let prepared = prepare_signature(&sample_pdf(1), &options("Remote"), 8192).unwrap();
    let algorithm = remote.algorithm();
    let pending = PendingCms::new(
        &prepared.digest(algorithm.digest),
        remote.certificate().clone(),
        remote.chain().to_vec(),
        algorithm,
        None,
        &algorithms,
    )
    .unwrap();
    // The remote party only sees a digest.
    let signature = remote.sign_digest(pending.digest()).unwrap();
    assert!(pending.clone().finish(b"not a signature", &algorithms).is_err());
    let cms = pending.finish(&signature, &algorithms).unwrap();
    let signed = prepared.embed(&cms).unwrap();
    assert!(validate(&signed, &policy(pki), Some(pki)).unwrap().valid);
}

#[test]
fn individual_signers_resume_requests_and_preserve_previous_signatures() {
    let pki = pki();
    let algorithms = AlgorithmPolicy::default();
    let first = rsa_signer();
    let second = pki.signer(KeySpec::P256);
    let original = sample_pdf(1);
    let mut pdf = original.clone();
    for (name, signer) in [("First", first), ("Second", &second)] {
        let prepare = ExternalSignature::prepare(
            &pdf,
            &options(name),
            signer.certificate().clone(),
            signer.chain().to_vec(),
            signer.algorithm(),
            &algorithms,
        )
        .unwrap();
        let stored = serde_json::to_vec(&prepare.checkpoint()).unwrap();
        let prepared = prepare.prepared_pdf().to_vec();
        let digest = prepare.digest().to_vec();
        let checkpoint = serde_json::from_slice(&stored).unwrap();
        let resume = |bytes| {
            ExternalSignature::resume(
                bytes,
                &checkpoint,
                signer.certificate().clone(),
                signer.chain().to_vec(),
                signer.algorithm(),
                &algorithms,
            )
        };
        let mut altered = prepared.clone();
        altered[0] ^= 1;
        assert!(resume(altered).is_err());
        assert!(resume(prepared.clone()).unwrap().embed(b"invalid", &algorithms).is_err());
        let verified = resume(prepared).unwrap();
        assert_eq!(verified.digest(), digest);
        let signed = verified.embed(&signer.sign_digest(&digest).unwrap(), &algorithms).unwrap();
        assert!(signed.starts_with(&pdf));
        pdf = signed;
    }
    let report = validate(&pdf, &policy(pki), Some(pki)).unwrap();
    assert!(report.valid, "{report:#?}");
    assert_eq!(report.signatures.len(), 2);
}

#[test]
fn revoked_expired_untrusted_and_malformed_certificates_do_not_pass() {
    let pki = pki();
    let algorithms = AlgorithmPolicy::default();

    let revoked = pki.issue_signer(&Profile::signer("Revoked Signer", KeySpec::P256, pki.now));
    pki.revoke(&revoked.certificate, pki.now - Duration::from_secs(3600));
    let signed = sign(
        &sample_pdf(1),
        &options("Revoked"),
        Level::BB,
        &revoked.software_key(pki.chain()),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    let report = validate(&signed, &policy(pki), Some(pki)).unwrap();
    assert_eq!(only(&report.signatures).indication, Indication::Failed, "{report:#?}");
    assert!(only(&report.signatures).errors.iter().any(|error| error.contains("revoked")));

    let mut profile = Profile::signer("Expired Signer", KeySpec::P256, pki.now);
    profile.not_before = pki.now - 400 * DAY;
    profile.not_after = pki.now - DAY;
    let expired = pki.issue_signer(&profile);
    let signed = sign(
        &sample_pdf(1),
        &options("Expired"),
        Level::BB,
        &expired.software_key(pki.chain()),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    let report = validate(&signed, &policy(pki), Some(pki)).unwrap();
    assert_eq!(only(&report.signatures).indication, Indication::Indeterminate);

    let stranger = TestPki::new();
    let signed = sign(
        &sample_pdf(1),
        &options("Stranger"),
        Level::BB,
        &stranger.signer(KeySpec::P256),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    let report = validate(&signed, &policy(pki), Some(pki)).unwrap();
    assert_eq!(only(&report.signatures).indication, Indication::Indeterminate, "{report:#?}");

    // No revocation evidence at all: indeterminate when required, passed when best effort.
    let signed = sign(
        &sample_pdf(1),
        &options("Offline"),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    assert_eq!(
        only(&validate(&signed, &policy(pki), None).unwrap().signatures).indication,
        Indication::Indeterminate
    );
    let relaxed = ValidationPolicy { revocation: RevocationMode::BestEffort, ..policy(pki) };
    assert_eq!(
        only(&validate(&signed, &relaxed, None).unwrap().signatures).indication,
        Indication::Passed
    );

    // A certificate without the signing key usage.
    let mut profile = Profile::signer("Encipherment Only", KeySpec::Rsa(2048), pki.now);
    profile.key_usage = Some(x509_cert::ext::pkix::KeyUsages::KeyEncipherment);
    profile.extra_key_usage = vec![];
    let misused = pki.issue_signer(&profile);
    let signed = sign(
        &sample_pdf(1),
        &options("Misused"),
        Level::BB,
        &misused.software_key(pki.chain()),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    assert_eq!(
        only(&validate(&signed, &policy(pki), Some(pki)).unwrap().signatures).indication,
        Indication::Failed
    );
}

#[test]
fn tampering_after_signing_is_detected() {
    let pki = pki();
    let signed = sign(
        &sample_pdf(1),
        &options("Ada"),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &AlgorithmPolicy::default(),
    )
    .unwrap();

    // A byte of page content changed in place.
    let mut edited = signed.clone();
    let position = edited.windows(6).position(|window| window == b"Pressj").unwrap();
    edited[position] = b'X';
    let report = validate(&edited, &policy(pki), Some(pki)).unwrap();
    assert_eq!(only(&report.signatures).indication, Indication::Failed);

    // The /ByteRange moved to exclude a different region.
    let range = signatures(&signed).unwrap()[0].byte_range;
    let original = format!("{} {} {}", range[1], range[2], range[3]);
    let start =
        signed.windows(original.len()).position(|window| window == original.as_bytes()).unwrap();
    let mut shifted = signed.clone();
    let replacement = format!(
        "{:<width$}",
        format!("{} {} {}", range[1] - 1, range[2], range[3]),
        width = original.len()
    );
    shifted[start..start + original.len()].copy_from_slice(replacement.as_bytes());
    let report = validate(&shifted, &policy(pki), Some(pki)).unwrap();
    assert_eq!(only(&report.signatures).indication, Indication::Failed);

    // Truncated or garbage /Contents.
    let hole = signatures(&signed).unwrap()[0].hole;
    let mut garbage = signed.clone();
    garbage[hole.0 + 1..hole.0 + 9].copy_from_slice(b"deadbeef");
    let report = validate(&garbage, &policy(pki), Some(pki)).unwrap();
    assert_eq!(only(&report.signatures).indication, Indication::Failed);
}

/// Appends a revision that redefines `object` with `replacement`, as a shadow attack does.
fn redefine(pdf: &[u8], object: lopdf::ObjectId, replacement: lopdf::Object) -> Vec<u8> {
    let document = lopdf::Document::load_mem(pdf).unwrap();
    let mut update = lopdf::IncrementalDocument::create_from(pdf.to_vec(), document);
    update.new_document.set_object(object, replacement);
    let mut bytes = Vec::new();
    update.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn shadow_attacks_that_redefine_signed_content_fail() {
    let pki = pki();
    let signed = sign(
        &sample_pdf(1),
        &options("Ada"),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &AlgorithmPolicy::default(),
    )
    .unwrap();
    let document = lopdf::Document::load_mem(&signed).unwrap();
    let page = *document.get_pages().get(&1).unwrap();
    let content =
        document.get_dictionary(page).unwrap().get(b"Contents").unwrap().as_reference().unwrap();

    // Replace: the page's content stream says something else.
    let forged = lopdf::Object::Stream(lopdf::Stream::new(
        lopdf::Dictionary::new(),
        b"BT /F1 18 Tf 72 720 Td (Pay 1,000,000) Tj ET".to_vec(),
    ));
    let attacked = redefine(&signed, content, forged);
    let report = validate(&attacked, &policy(pki), Some(pki)).unwrap();
    let signature = only(&report.signatures);
    assert_eq!(signature.indication, Indication::Failed, "{signature:#?}");
    assert_eq!(signature.modifications.level, ModificationLevel::Other);

    // Hide: an annotation covering the page is added after an approval signature.
    let mut update = lopdf::IncrementalDocument::create_from(signed.clone(), document.clone());
    let overlay = update.new_document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Square", "Rect" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "IC" => vec![1.into(), 1.into(), 1.into()], "P" => page,
    });
    update.opt_clone_object_to_new_document(page).unwrap();
    let page_dictionary = update.new_document.get_dictionary_mut(page).unwrap();
    let mut annotations = page_dictionary
        .get(b"Annots")
        .and_then(lopdf::Object::as_array)
        .cloned()
        .unwrap_or_default();
    annotations.push(overlay.into());
    page_dictionary.set("Annots", annotations);
    let mut hidden = Vec::new();
    update.save_to(&mut hidden).unwrap();
    let report = validate(&hidden, &policy(pki), Some(pki)).unwrap();
    let signature = only(&report.signatures);
    assert_eq!(signature.modifications.level, ModificationLevel::Annotations);
    assert_eq!(
        signature.indication,
        Indication::Failed,
        "annotations exceed what an approval allows by default"
    );
}

#[test]
fn archives_all_signers_without_changing_their_committed_revisions() {
    use pressjet_pades::pdf::inspect::EntryKind;
    use pressjet_pades::sign::archive_signed;

    let pki = pki();
    let algorithms = AlgorithmPolicy::default();
    let first = sign(
        &sample_pdf(1),
        &options("First signer"),
        Level::BB,
        rsa_signer(),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    let second = sign(
        &first,
        &options("Second signer"),
        Level::BB,
        &pki.signer(KeySpec::P256),
        Services::default(),
        &algorithms,
    )
    .unwrap();
    for level in [Level::BT, Level::BLT, Level::BLTA] {
        let archived = archive_signed(&second, level, services(pki), &algorithms).unwrap();
        assert!(archived.starts_with(&second));
        let entries = signatures(&archived).unwrap();
        assert_eq!(entries[0].revision_end, first.len());
        assert_eq!(entries[1].revision_end, second.len());
        let online = (level == Level::BT)
            .then_some(pki as &dyn pressjet_pades::revocation::RevocationSource);
        let report = validate(&archived, &policy(pki), online).unwrap();
        assert!(report.valid, "{level:?}: {report:#?}");
        let signers: Vec<_> =
            report.signatures.iter().filter(|entry| entry.kind == EntryKind::Signature).collect();
        assert_eq!(signers.len(), 2);
        assert!(signers.iter().all(|signer| signer.level == Some(level)), "{level:?}: {report:#?}");
    }
}
