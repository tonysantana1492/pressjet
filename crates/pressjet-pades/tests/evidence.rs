//! The evidence primitives end to end: an audit trail sealed in a time-stamped completion
//! certificate, opened against the trust anchors, and a signed QR payload.

use std::time::SystemTime;

use pressjet_pades::evidence::{
    AuditTrail, CompletionCertificate, Consent, SignerRecord, qr_payload, verify_qr_payload,
};
use pressjet_pades::testkit::{KeySpec, TestPki, sample_pdf};
use pressjet_pades::{AlgorithmPolicy, DigestAlgorithm, SigningProvider, TrustStore};
use serde_json::json;

#[test]
fn a_sealed_completion_certificate_opens_only_with_its_pdf_and_trail() {
    let pki = TestPki::new();
    let policy = AlgorithmPolicy::default();
    let seal_key = pki.signer(KeySpec::P256);
    let original = sample_pdf(1);
    let signed = sample_pdf(2);
    let now = SystemTime::now();

    let mut trail = AuditTrail::default();
    trail.append(now, "created", Some("sender@example.test"), json!({ "document": "lease.pdf" }));
    trail.append(now, "consented", Some("ana@example.test"), json!({ "consent": "v3" }));
    trail.append(now, "signed", Some("ana@example.test"), json!({ "field": "Signature1" }));
    let signer = SignerRecord {
        name: "Ana García".into(),
        email: Some("ana@example.test".into()),
        identity_verification: Some(json!({ "method": "email-otp" })),
        consent: Some(Consent {
            text_sha256: "0".repeat(64),
            accepted_at: "2026-12-03T10:00:00Z".into(),
            ip_address: Some("192.0.2.10".into()),
            user_agent: Some("Example Browser".into()),
        }),
        signed_at: "2026-12-03T10:01:00Z".into(),
        signature_field: Some("Signature1".into()),
    };
    let certificate =
        CompletionCertificate::new("lease.pdf", &original, &signed, vec![signer], &trail, now);
    let sealed = certificate.seal(&seal_key, Some(&pki), &policy).unwrap();

    let trust = TrustStore::new(vec![pki.root.certificate.clone()]);
    let opened =
        CompletionCertificate::open(&sealed, &trust, Some(&signed), Some(&trail), &policy).unwrap();
    assert_eq!(opened.certificate, certificate);
    assert!(opened.time_stamped_at.is_some());
    assert!(opened.issuer.contains("Pressjet Test Signer"));

    // A different PDF, an edited trail, an untrusted root or a changed byte are all refused.
    assert!(CompletionCertificate::open(&sealed, &trust, Some(&original), None, &policy).is_err());
    let mut edited = trail.clone();
    edited.events[1].actor = Some("mallory@example.test".into());
    assert!(CompletionCertificate::open(&sealed, &trust, None, Some(&edited), &policy).is_err());
    let stranger = TestPki::new();
    let other_trust = TrustStore::new(vec![stranger.root.certificate.clone()]);
    assert!(CompletionCertificate::open(&sealed, &other_trust, None, None, &policy).is_err());
    let mut tampered = sealed.clone();
    let position = tampered.windows(9).position(|window| window == b"lease.pdf").unwrap();
    tampered[position] = b'L';
    assert!(CompletionCertificate::open(&tampered, &trust, None, None, &policy).is_err());
}

#[test]
fn a_qr_payload_names_the_document_and_the_certificate() {
    let pki = TestPki::new();
    let policy = AlgorithmPolicy::default();
    for key in [pki.signer(KeySpec::P256), pki.signer(KeySpec::Rsa(2048))] {
        let document = sample_pdf(1);
        let payload = qr_payload(&document, &key, &policy).unwrap();
        assert!(payload.starts_with("PJQ1."));
        let digest = key.algorithm().digest;
        let certificate = key.certificate();
        assert!(verify_qr_payload(&payload, &document, certificate, digest, &policy).is_ok());
        assert!(verify_qr_payload(&payload, &sample_pdf(2), certificate, digest, &policy).is_err());
        let other = pki.signer(KeySpec::P256);
        assert!(
            verify_qr_payload(
                &payload,
                &document,
                other.certificate(),
                DigestAlgorithm::Sha256,
                &policy
            )
            .is_err()
        );
        let mut forged = payload.clone();
        forged.replace_range(10..12, "AA");
        assert!(verify_qr_payload(&forged, &document, certificate, digest, &policy).is_err());
    }
    // A P-256 payload fits a QR code comfortably.
    let payload = qr_payload(&sample_pdf(1), &pki.signer(KeySpec::P256), &policy).unwrap();
    assert!(payload.len() < 200, "{}", payload.len());
}
