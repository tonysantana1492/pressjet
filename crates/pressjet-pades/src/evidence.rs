//! Reusable evidence primitives for electronic-signature platforms: a hash-chained audit trail,
//! a signed and time-stamped completion certificate, and a compact signed payload for QR codes.
//!
//! These record what a workflow decided; they do not verify anyone's identity or obtain consent.
//! The platform does that and records the outcome here.

use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use der::{Decode, Encode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use x509_cert::Certificate;

use crate::algorithm::{AlgorithmPolicy, DigestAlgorithm, oid};
use crate::chain::{Purpose, TrustStore, build_path, subject, verify_path};
use crate::clock;
use crate::cms::{CertificateBinding, ParsedCms, sign_attached};
use crate::error::{Error, Result};
use crate::key::PublicKey;
use crate::provider::{SigningProvider, sign_checked};
use crate::report::format_time;
use crate::sign::add_signature_timestamp;
use crate::tsp::{TimestampAuthority, verify_token};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// JSON with object keys sorted at every level, so equal values always hash the same.
pub fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(entries) => {
            let mut keys: Vec<&String> = entries.keys().collect();
            keys.sort();
            let members: Vec<String> = keys
                .into_iter()
                .map(|key| {
                    format!("{}:{}", Value::String(key.clone()), canonical_json(&entries[key]))
                })
                .collect();
            format!("{{{}}}", members.join(","))
        }
        Value::Array(items) => {
            format!("[{}]", items.iter().map(canonical_json).collect::<Vec<_>>().join(","))
        }
        other => other.to_string(),
    }
}

const AUDIT_DOMAIN: &[u8] = b"pressjet-audit-event-v1\0";
const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// One event of an [`AuditTrail`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuditEvent {
    pub sequence: u64,
    pub time: String,
    pub kind: String,
    pub actor: Option<String>,
    pub data: Value,
    /// The hash of the previous event, or 64 zeros for the first.
    pub previous: String,
    /// SHA-256 over the domain label and the canonical JSON of every other field.
    pub hash: String,
}

fn event_hash(
    sequence: u64,
    time: &str,
    kind: &str,
    actor: Option<&str>,
    data: &Value,
    previous: &str,
) -> String {
    let body = serde_json::json!({
        "sequence": sequence, "time": time, "kind": kind, "actor": actor, "data": data, "previous": previous,
    });
    let mut message = AUDIT_DOMAIN.to_vec();
    message.extend_from_slice(canonical_json(&body).as_bytes());
    hex(&DigestAlgorithm::Sha256.digest(&message))
}

/// An append-only, hash-chained list of events. Changing, removing or reordering any event
/// breaks every hash after it; sealing the head with [`CompletionCertificate`] fixes the whole
/// chain under a signature and a time-stamp.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AuditTrail {
    pub events: Vec<AuditEvent>,
}

impl AuditTrail {
    pub fn append(
        &mut self,
        time: SystemTime,
        kind: &str,
        actor: Option<&str>,
        data: Value,
    ) -> &AuditEvent {
        let sequence = self.events.len() as u64;
        let previous = self.head();
        let time = format_time(time);
        let hash = event_hash(sequence, &time, kind, actor, &data, &previous);
        self.events.push(AuditEvent {
            sequence,
            time,
            kind: kind.to_owned(),
            actor: actor.map(str::to_owned),
            data,
            previous,
            hash,
        });
        self.events.last().expect("just pushed")
    }

    /// The hash of the last event, or 64 zeros for an empty trail.
    pub fn head(&self) -> String {
        self.events.last().map_or_else(|| GENESIS.to_owned(), |event| event.hash.clone())
    }

    /// Recomputes every hash and link.
    pub fn verify(&self) -> Result<()> {
        let mut previous = GENESIS.to_owned();
        for (index, event) in self.events.iter().enumerate() {
            let expected = event_hash(
                event.sequence,
                &event.time,
                &event.kind,
                event.actor.as_deref(),
                &event.data,
                &event.previous,
            );
            if event.sequence != index as u64
                || event.previous != previous
                || event.hash != expected
            {
                return Err(Error::Encoding(format!("the audit trail is broken at event {index}")));
            }
            previous = event.hash.clone();
        }
        Ok(())
    }
}

/// What the signer agreed to and how the platform recorded it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Consent {
    /// SHA-256 of the exact consent text shown.
    pub text_sha256: String,
    pub accepted_at: String,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
}

/// One signer as the platform identified them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignerRecord {
    pub name: String,
    pub email: Option<String>,
    /// How the platform verified the signer (method, provider, reference), as it chooses to
    /// record it.
    pub identity_verification: Option<Value>,
    pub consent: Option<Consent>,
    pub signed_at: String,
    /// The PDF signature field this signer's signature is in, if any.
    pub signature_field: Option<String>,
}

/// A statement that a document was completed: its hashes, its signers, and the head of its audit
/// trail. [`CompletionCertificate::seal`] signs it as an attached CMS with a time-stamp.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompletionCertificate {
    pub version: String,
    pub document_name: String,
    pub original_sha256: String,
    pub final_sha256: String,
    pub signers: Vec<SignerRecord>,
    pub audit_trail_head: String,
    pub completed_at: String,
}

/// What [`CompletionCertificate::open`] proved.
#[derive(Clone, Debug)]
pub struct OpenedCertificate {
    pub certificate: CompletionCertificate,
    pub issuer: String,
    /// The time-stamp's time, when the sealed file carries a valid one.
    pub time_stamped_at: Option<SystemTime>,
}

impl CompletionCertificate {
    pub const VERSION: &'static str = "pressjet-completion-v1";

    pub fn new(
        document_name: &str,
        original: &[u8],
        final_pdf: &[u8],
        signers: Vec<SignerRecord>,
        trail: &AuditTrail,
        completed_at: SystemTime,
    ) -> Self {
        Self {
            version: Self::VERSION.into(),
            document_name: document_name.into(),
            original_sha256: hex(&DigestAlgorithm::Sha256.digest(original)),
            final_sha256: hex(&DigestAlgorithm::Sha256.digest(final_pdf)),
            signers,
            audit_trail_head: trail.head(),
            completed_at: format_time(completed_at),
        }
    }

    /// Signs the canonical JSON as an attached CMS, time-stamped when an authority is given.
    /// The result is a `.p7m` that OpenSSL can verify (`openssl cms -verify -inform DER`).
    pub fn seal(
        &self,
        provider: &dyn SigningProvider,
        timestamps: Option<&dyn TimestampAuthority>,
        policy: &AlgorithmPolicy,
    ) -> Result<Vec<u8>> {
        let content = canonical_json(
            &serde_json::to_value(self).map_err(|_| Error::Encoding("the certificate".into()))?,
        );
        let cms = sign_attached(content.as_bytes(), provider, policy)?;
        match timestamps {
            Some(authority) => add_signature_timestamp(&cms, authority, policy),
            None => Ok(cms),
        }
    }

    /// Verifies a sealed certificate against `trust` and, when given, the final PDF and audit
    /// trail it names. The signer's path is checked at the time-stamp's time when one is valid.
    pub fn open(
        sealed: &[u8],
        trust: &TrustStore,
        final_pdf: Option<&[u8]>,
        trail: Option<&AuditTrail>,
        policy: &AlgorithmPolicy,
    ) -> Result<OpenedCertificate> {
        let parsed = ParsedCms::parse(sealed)?;
        let verified = parsed.verify(None, &[], CertificateBinding::V2, policy)?;
        let content =
            parsed.content()?.ok_or_else(|| Error::Encoding("the certificate is empty".into()))?;
        let certificate: CompletionCertificate = serde_json::from_slice(&content)
            .map_err(|_| Error::Encoding("the certificate's JSON is not valid".into()))?;
        if certificate.version != Self::VERSION {
            return Err(Error::Encoding("an unknown completion certificate version".into()));
        }
        let mut time_stamped_at = None;
        if let Some(token) = parsed.unsigned_values(oid::SIGNATURE_TIME_STAMP).first() {
            let digest = DigestAlgorithm::from_oid(&parsed.signer.digest_alg.oid)?;
            let (info, _) = verify_token(
                &token.to_der()?,
                digest,
                &digest.digest(parsed.signature_value()),
                policy,
            )?;
            let path = build_path(&info.authority, &info.certificates, trust, policy)?;
            verify_path(&path, info.time, Purpose::Timestamping, policy)?;
            time_stamped_at = Some(info.time);
        }
        let path = build_path(&verified.certificate, &parsed.certificates, trust, policy)?;
        verify_path(
            &path,
            time_stamped_at.unwrap_or_else(clock::now),
            Purpose::DocumentSigning,
            policy,
        )?;
        if let Some(pdf) = final_pdf
            && hex(&DigestAlgorithm::Sha256.digest(pdf)) != certificate.final_sha256
        {
            return Err(Error::Encoding("the PDF is not the one the certificate names".into()));
        }
        if let Some(trail) = trail {
            trail.verify()?;
            if trail.head() != certificate.audit_trail_head {
                return Err(Error::Encoding(
                    "the audit trail is not the one the certificate names".into(),
                ));
            }
        }
        Ok(OpenedCertificate {
            certificate,
            issuer: subject(&verified.certificate),
            time_stamped_at,
        })
    }
}

const QR_PREFIX: &str = "PJQ1";

/// A compact signed statement for a QR code: `PJQ1.<sha256 of the PDF>.<signature>.<key id>`,
/// each part base64url. The key id is the first 8 bytes of the SHA-256 of the certificate, so a
/// verifier can choose the right certificate. With a P-256 key the payload is about 190
/// characters, which fits a version 9 QR code at level M.
pub fn qr_payload(
    document: &[u8],
    provider: &dyn SigningProvider,
    policy: &AlgorithmPolicy,
) -> Result<String> {
    let document_digest = DigestAlgorithm::Sha256.digest(document);
    let message = [QR_PREFIX.as_bytes(), b".", &document_digest].concat();
    let digest = provider.algorithm().digest.digest(&message);
    let signature = sign_checked(provider, &digest, policy)?;
    let key_id = &DigestAlgorithm::Sha256.digest(&provider.certificate().to_der()?)[..8];
    Ok(format!(
        "{QR_PREFIX}.{}.{}.{}",
        URL_SAFE_NO_PAD.encode(&document_digest),
        URL_SAFE_NO_PAD.encode(signature),
        URL_SAFE_NO_PAD.encode(key_id)
    ))
}

/// Checks a QR payload against the document and the certificate it claims; returns the
/// certificate's subject. The certificate itself is checked like any other, by the caller.
pub fn verify_qr_payload(
    payload: &str,
    document: &[u8],
    certificate: &Certificate,
    signature_digest: DigestAlgorithm,
    policy: &AlgorithmPolicy,
) -> Result<String> {
    let invalid = || Error::Encoding("not a Pressjet QR payload".into());
    let parts: Vec<&str> = payload.split('.').collect();
    let [prefix, digest, signature, key_id] = parts.as_slice() else { return Err(invalid()) };
    if *prefix != QR_PREFIX {
        return Err(invalid());
    }
    let digest = URL_SAFE_NO_PAD.decode(digest).map_err(|_| invalid())?;
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| invalid())?;
    let key_id = URL_SAFE_NO_PAD.decode(key_id).map_err(|_| invalid())?;
    if key_id != DigestAlgorithm::Sha256.digest(&certificate.to_der()?)[..8] {
        return Err(Error::Certificate("the payload names a different certificate".into()));
    }
    if digest != DigestAlgorithm::Sha256.digest(document) {
        return Err(Error::Encoding("the payload is for a different document".into()));
    }
    let key = PublicKey::from_spki(certificate.tbs_certificate().subject_public_key_info())?;
    let scheme = match key {
        PublicKey::Rsa(_) => crate::algorithm::SignatureScheme::RsaPkcs1v15,
        _ => crate::algorithm::SignatureScheme::Ecdsa,
    };
    let message = [QR_PREFIX.as_bytes(), b".", &digest].concat();
    let algorithm = crate::algorithm::SignatureAlgorithm::new(scheme, signature_digest);
    key.verify_message(algorithm, &message, &signature, policy).or_else(|_| {
        let pss = crate::algorithm::SignatureAlgorithm::new(
            crate::algorithm::SignatureScheme::RsaPss,
            signature_digest,
        );
        key.verify_message(pss, &message, &signature, policy)
    })?;
    Ok(subject(certificate))
}

/// Reads a certificate from DER, for callers holding raw bytes.
pub fn certificate_from_der(der: &[u8]) -> Result<Certificate> {
    Ok(Certificate::from_der(der)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys_at_every_level() {
        let value =
            serde_json::json!({ "b": 1, "a": { "d": [3, { "z": true, "y": null }], "c": "x" } });
        assert_eq!(canonical_json(&value), r#"{"a":{"c":"x","d":[3,{"y":null,"z":true}]},"b":1}"#);
    }

    #[test]
    fn the_audit_trail_detects_edits_removals_and_reordering() {
        let mut trail = AuditTrail::default();
        let start = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        trail.append(
            start,
            "created",
            Some("sender@example.test"),
            serde_json::json!({ "document": "lease.pdf" }),
        );
        trail.append(start, "viewed", Some("ana@example.test"), serde_json::json!({}));
        trail.append(
            start,
            "signed",
            Some("ana@example.test"),
            serde_json::json!({ "field": "Signature1" }),
        );
        assert!(trail.verify().is_ok());

        let mut edited = trail.clone();
        edited.events[1].actor = Some("mallory@example.test".into());
        assert!(edited.verify().is_err());
        let mut removed = trail.clone();
        removed.events.remove(1);
        assert!(removed.verify().is_err());
        let mut reordered = trail.clone();
        reordered.events.swap(1, 2);
        assert!(reordered.verify().is_err());
    }
}
