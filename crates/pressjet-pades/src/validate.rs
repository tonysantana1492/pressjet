//! Validation of every signature and document time-stamp in a PDF, following the structure of
//! ETSI EN 319 102-1: each one ends as PASSED, FAILED or INDETERMINATE, with the reasons.
//!
//! Proof of existence: a valid time-stamp proves a signature existed at its time. Document
//! time-stamps are checked newest first; each one that passes becomes the control time for
//! everything it covers, so certificates that expired since then still validate, provided the
//! revocation data embedded before that time shows they were not revoked.

use std::time::{Duration, SystemTime};

use der::{Decode, Encode};
use serde::Serialize;
use x509_cert::Certificate;
use x509_tsp::TstInfo;

use crate::algorithm::{AlgorithmPolicy, DigestAlgorithm, oid};
use crate::chain::{Purpose, TrustStore, build_path, subject, verify_path};
use crate::clock;
use crate::cms::{CertificateBinding, ParsedCms};
use crate::error::{Error, Result};
use crate::pdf::diff::{ModificationLevel, Modifications, analyse};
use crate::pdf::dss;
use crate::pdf::inspect::{EntryKind, SignatureEntry, signatures};
use crate::pdf::prepare::{DocMdpPermission, FieldLock};
use crate::report::{serialize_optional_time, serialize_time};
use crate::revocation::{
    Evidence, EvidenceKind, RevocationSource, Status as Revocation, check_crl, check_ocsp,
    has_no_check,
};
use crate::sign::Level;
use crate::tsp::{CLOCK_SKEW, verify_token};

/// How strictly revocation is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevocationMode {
    /// Every non-anchor certificate needs acceptable revocation evidence.
    Require,
    /// Missing evidence is a warning; revoked certificates still fail.
    BestEffort,
    /// No revocation checking.
    Off,
}

#[derive(Clone, Debug)]
pub struct ValidationPolicy {
    pub algorithms: AlgorithmPolicy,
    pub trust: TrustStore,
    /// The validation time; now when absent.
    pub time: Option<SystemTime>,
    pub revocation: RevocationMode,
    /// Revocation evidence issued up to this long before the time it must cover is accepted.
    pub revocation_grace: Duration,
    /// What an uncertified document may change after an approval signature.
    pub uncertified_allows: ModificationLevel,
}

impl ValidationPolicy {
    pub fn new(trust: TrustStore) -> Self {
        Self {
            algorithms: AlgorithmPolicy::default(),
            trust,
            time: None,
            revocation: RevocationMode::Require,
            revocation_grace: Duration::from_secs(24 * 3600),
            uncertified_allows: ModificationLevel::FormFilling,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Indication {
    Passed,
    Failed,
    Indeterminate,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateSummary {
    pub subject: String,
    pub issuer: String,
    pub serial: String,
    #[serde(serialize_with = "serialize_time")]
    pub not_before: SystemTime,
    #[serde(serialize_with = "serialize_time")]
    pub not_after: SystemTime,
}

impl CertificateSummary {
    fn of(certificate: &Certificate) -> Self {
        let (not_before, not_after) = crate::chain::validity(certificate);
        Self {
            subject: subject(certificate),
            issuer: certificate.tbs_certificate().issuer().to_string(),
            serial: certificate
                .tbs_certificate()
                .serial_number()
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            not_before,
            not_after,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevocationCheck {
    pub subject: String,
    pub result: String,
    pub source: Option<EvidenceKind>,
    /// Whether the evidence came from the PDF's DSS (needed for B-LT).
    pub embedded: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimestampSummary {
    pub indication: Indication,
    #[serde(serialize_with = "serialize_optional_time")]
    pub time: Option<SystemTime>,
    pub authority: Option<String>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureReport {
    pub field: String,
    pub kind: EntryKind,
    pub indication: Indication,
    pub sub_filter: Option<String>,
    pub level: Option<Level>,
    pub signer: Option<CertificateSummary>,
    pub algorithm: Option<String>,
    pub claimed_time: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    /// The earliest time a valid time-stamp proves the signature existed.
    #[serde(serialize_with = "serialize_optional_time")]
    pub proof_of_existence: Option<SystemTime>,
    pub timestamp: Option<TimestampSummary>,
    pub certificate_path: Vec<String>,
    pub revocation: Vec<RevocationCheck>,
    pub covers_whole_document: bool,
    pub modifications: Modifications,
    pub certification: Option<DocMdpPermission>,
    pub lock: Option<FieldLock>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationReport {
    /// Whether every signature and time-stamp passed.
    pub valid: bool,
    #[serde(serialize_with = "serialize_time")]
    pub validation_time: SystemTime,
    pub signatures: Vec<SignatureReport>,
}

/// Revocation evidence available to the validator: the DSS, and optionally a live source.
struct EvidencePool<'a> {
    ocsps: Vec<Vec<u8>>,
    crls: Vec<Vec<u8>>,
    online: Option<&'a dyn RevocationSource>,
}

impl EvidencePool<'_> {
    /// Acceptable evidence for `certificate` at `control`, and whether it came from the PDF.
    fn find(
        &self,
        certificate: &Certificate,
        issuer: &Certificate,
        control: SystemTime,
        now: SystemTime,
        policy: &ValidationPolicy,
    ) -> Option<(Evidence, bool)> {
        let acceptable = |evidence: &Evidence| {
            evidence.this_update <= now + CLOCK_SKEW
                && evidence.this_update + policy.revocation_grace >= control
                && evidence.next_update.is_none_or(|next| next + CLOCK_SKEW >= control.min(now))
                && evidence_signer_valid(evidence, issuer)
        };
        let algorithms = &policy.algorithms;
        let embedded = self
            .ocsps
            .iter()
            .filter_map(|response| check_ocsp(response, certificate, issuer, algorithms).ok())
            .chain(
                self.crls
                    .iter()
                    .filter_map(|crl| check_crl(crl, certificate, issuer, algorithms).ok()),
            )
            .filter(acceptable)
            .max_by_key(|evidence| evidence.this_update);
        if let Some(evidence) = embedded {
            return Some((evidence, true));
        }
        let online = self.online?;
        let fetched = online
            .ocsp(certificate, issuer)
            .and_then(|response| check_ocsp(&response, certificate, issuer, algorithms))
            .ok()
            .filter(acceptable)
            .or_else(|| {
                online
                    .crl(certificate)
                    .and_then(|crl| check_crl(&crl, certificate, issuer, algorithms))
                    .ok()
                    .filter(acceptable)
            })?;
        Some((fetched, false))
    }
}

/// A delegated OCSP responder must have been valid when it answered and must declare
/// id-pkix-ocsp-nocheck: this validator does not chase the responder's own revocation status.
fn evidence_signer_valid(evidence: &Evidence, issuer: &Certificate) -> bool {
    if evidence.signer == *issuer {
        return true;
    }
    let (not_before, not_after) = crate::chain::validity(&evidence.signer);
    evidence.produced_at >= not_before
        && evidence.produced_at <= not_after
        && has_no_check(&evidence.signer)
}

/// The result of checking one certificate path.
struct PathCheck {
    path: Vec<Certificate>,
    errors: Vec<String>,
    indeterminate: Vec<String>,
    warnings: Vec<String>,
    revocation: Vec<RevocationCheck>,
    /// Every non-anchor certificate had embedded evidence.
    fully_embedded: bool,
}

#[allow(clippy::too_many_arguments)]
fn check_path(
    leaf: &Certificate,
    pool: &[Certificate],
    purpose: Purpose,
    control: SystemTime,
    now: SystemTime,
    evidence: &EvidencePool,
    policy: &ValidationPolicy,
) -> PathCheck {
    let mut check = PathCheck {
        path: Vec::new(),
        errors: Vec::new(),
        indeterminate: Vec::new(),
        warnings: Vec::new(),
        revocation: Vec::new(),
        fully_embedded: true,
    };
    let path = match build_path(leaf, pool, &policy.trust, &policy.algorithms) {
        Ok(path) => path,
        Err(Error::Policy(reason)) => {
            check.errors.push(reason);
            return check;
        }
        Err(error) => {
            check.indeterminate.push(error.to_string());
            check.fully_embedded = false;
            return check;
        }
    };
    if let Err(error) = verify_path(&path, control, purpose, &policy.algorithms) {
        match error {
            Error::Certificate(reason)
                if reason.contains("expired") || reason.contains("not yet valid") =>
            {
                check.indeterminate.push(reason)
            }
            other => check.errors.push(other.to_string()),
        }
    }
    if policy.revocation != RevocationMode::Off {
        for pair in path.windows(2) {
            let (certificate, issuer) = (&pair[0], &pair[1]);
            let name = subject(certificate);
            match evidence.find(certificate, issuer, control, now, policy) {
                Some((found, embedded)) => {
                    check.fully_embedded &= embedded;
                    let result = match found.status {
                        Revocation::Good => "good".to_string(),
                        Revocation::Revoked { at } if at <= control => {
                            check.errors.push(format!(
                                "{name} was revoked before the signature was proven to exist"
                            ));
                            format!("revoked at {}", crate::report::format_time(at))
                        }
                        Revocation::Revoked { at } => {
                            check
                                .warnings
                                .push(format!("{name} was revoked after the proof of existence"));
                            format!(
                                "revoked at {} (after the proof of existence)",
                                crate::report::format_time(at)
                            )
                        }
                        Revocation::Unknown => {
                            check.indeterminate.push(format!("the responder does not know {name}"));
                            "unknown".into()
                        }
                    };
                    check.revocation.push(RevocationCheck {
                        subject: name,
                        result,
                        source: Some(found.kind),
                        embedded,
                    });
                }
                None => {
                    check.fully_embedded = false;
                    let message = format!("no acceptable revocation evidence for {name}");
                    if policy.revocation == RevocationMode::Require {
                        check.indeterminate.push(message);
                    } else {
                        check.warnings.push(message);
                    }
                    check.revocation.push(RevocationCheck {
                        subject: name,
                        result: "missing".into(),
                        source: None,
                        embedded: false,
                    });
                }
            }
        }
    }
    check.path = path;
    check
}

/// The digest algorithm a token's message imprint uses, read without verifying it.
fn token_digest(token: &[u8]) -> Result<DigestAlgorithm> {
    let cms = ParsedCms::parse(token)?;
    let content = cms.content()?.ok_or_else(|| Error::Timestamp("an empty token".into()))?;
    let tst = TstInfo::from_der(&content)
        .map_err(|_| Error::Timestamp("an unreadable TSTInfo".into()))?;
    DigestAlgorithm::from_oid(&tst.message_imprint.hash_algorithm.oid)
}

/// Verifies a time-stamp token over `imprint_of(digest)` and its authority's path at `control`.
fn check_timestamp(
    token: &[u8],
    imprint_of: &dyn Fn(DigestAlgorithm) -> Vec<u8>,
    extra: &[Certificate],
    control: SystemTime,
    now: SystemTime,
    evidence: &EvidencePool,
    policy: &ValidationPolicy,
) -> (TimestampSummary, Option<PathCheck>) {
    let failed = |error: String| TimestampSummary {
        indication: Indication::Failed,
        time: None,
        authority: None,
        errors: vec![error],
    };
    let digest = match token_digest(token) {
        Ok(digest) => digest,
        Err(error) => return (failed(error.to_string()), None),
    };
    let (info, _) = match verify_token(token, digest, &imprint_of(digest), &policy.algorithms) {
        Ok(verified) => verified,
        Err(error) => return (failed(error.to_string()), None),
    };
    let mut summary = TimestampSummary {
        indication: Indication::Passed,
        time: Some(info.time),
        authority: Some(subject(&info.authority)),
        errors: Vec::new(),
    };
    if info.time > now + CLOCK_SKEW {
        summary.indication = Indication::Failed;
        summary.errors.push("the time-stamp is in the future".into());
    }
    let mut pool = info.certificates.clone();
    pool.extend_from_slice(extra);
    let path =
        check_path(&info.authority, &pool, Purpose::Timestamping, control, now, evidence, policy);
    if !path.errors.is_empty() {
        summary.indication = Indication::Failed;
        summary.errors.extend(path.errors.iter().cloned());
    } else if !path.indeterminate.is_empty() && summary.indication == Indication::Passed {
        summary.indication = Indication::Indeterminate;
        summary.errors.extend(path.indeterminate.iter().cloned());
    }
    (summary, Some(path))
}

fn range_digest(bytes: &[u8], range: [usize; 4], digest: DigestAlgorithm) -> Vec<u8> {
    let mut hasher = digest.hasher();
    hasher.update(&bytes[range[0]..range[0] + range[1]]);
    hasher.update(&bytes[range[2]..range[2] + range[3]]);
    hasher.finish()
}

/// Validates every signature and document time-stamp of `bytes`. `online`, when given, is asked
/// for revocation evidence the PDF does not carry; give it a transport restricted to known hosts,
/// because the certificates in an untrusted PDF choose the URLs.
pub fn validate(
    bytes: &[u8],
    policy: &ValidationPolicy,
    online: Option<&dyn RevocationSource>,
) -> Result<ValidationReport> {
    let now = policy.time.unwrap_or_else(clock::now);
    let entries = signatures(bytes)?;
    let document = lopdf::Document::load_mem(bytes)
        .map_err(|_| Error::Pdf("the PDF could not be parsed".into()))?;
    let stored = dss::read(&document);
    let stored_certificates: Vec<Certificate> =
        stored.certificates.iter().filter_map(|der| Certificate::from_der(der).ok()).collect();
    let evidence = EvidencePool { ocsps: stored.ocsps.clone(), crls: stored.crls.clone(), online };

    // Document time-stamps, newest first: each valid one is the control time for older content.
    let mut reports: Vec<Option<SignatureReport>> = vec![None; entries.len()];
    let mut proofs: Vec<(usize, SystemTime)> = Vec::new();
    let control_for = |revision_end: usize, proofs: &[(usize, SystemTime)]| {
        proofs.iter().filter(|(end, _)| *end > revision_end).map(|(_, time)| *time).min()
    };

    for (index, entry) in entries.iter().enumerate().rev() {
        if entry.kind != EntryKind::DocumentTimestamp {
            continue;
        }
        let control = control_for(entry.revision_end, &proofs).unwrap_or(now);
        let mut report = base_report(entry, bytes.len());
        if entry.sub_filter.as_deref() != Some("ETSI.RFC3161") {
            report.errors.push("a document time-stamp must use ETSI.RFC3161".into());
        }
        if report.errors.is_empty() && entry.problems.is_empty() {
            let (summary, path) = check_timestamp(
                &entry.contents,
                &|digest| range_digest(bytes, entry.byte_range, digest),
                &stored_certificates,
                control,
                now,
                &evidence,
                policy,
            );
            if let Some(path) = &path {
                report.certificate_path = path.path.iter().map(subject).collect();
                report.revocation = path.revocation.clone();
                report.warnings.extend(path.warnings.iter().cloned());
            }
            report.signer =
                path.as_ref().and_then(|path| path.path.first()).map(CertificateSummary::of);
            report.indication = summary.indication;
            report.errors.extend(summary.errors.iter().cloned());
            if summary.indication == Indication::Passed
                && let Some(time) = summary.time
            {
                proofs.push((entry.revision_end, time));
                report.proof_of_existence = Some(time);
            }
            report.timestamp = Some(summary);
        } else {
            report.indication = Indication::Failed;
            report.errors.extend(entry.problems.iter().cloned());
        }
        reports[index] = Some(report);
    }

    let mut locks: Vec<FieldLock> = Vec::new();
    let certification = entries.iter().find_map(|entry| entry.certification);
    for (index, entry) in entries.iter().enumerate() {
        if let Some(lock) = &entry.lock {
            locks.push(lock.clone());
        }
        if entry.kind != EntryKind::Signature {
            continue;
        }
        let report = validate_signature(
            bytes,
            entry,
            &locks,
            certification,
            index == 0,
            control_for(entry.revision_end, &proofs),
            &stored_certificates,
            &evidence,
            &document,
            &entries,
            &proofs,
            now,
            policy,
        );
        reports[index] = Some(report);
    }
    // Modification checks for document time-stamps: only validation data may follow.
    for (index, entry) in entries.iter().enumerate() {
        if entry.kind == EntryKind::DocumentTimestamp
            && let Some(report) = reports[index].as_mut()
        {
            match analyse(bytes, entry.revision_end, &[]) {
                Ok(modifications) => {
                    if modifications.level > ModificationLevel::Signatures {
                        report.warnings.push("the document changed after this time-stamp".into());
                    }
                    report.modifications = modifications;
                }
                Err(error) => report.errors.push(error.to_string()),
            }
        }
    }

    let signatures: Vec<SignatureReport> = reports.into_iter().flatten().collect();
    let valid = !signatures.is_empty()
        && signatures.iter().all(|report| report.indication == Indication::Passed);
    Ok(ValidationReport { valid, validation_time: now, signatures })
}

fn base_report(entry: &SignatureEntry, length: usize) -> SignatureReport {
    SignatureReport {
        field: entry.field.clone(),
        kind: entry.kind,
        indication: Indication::Passed,
        sub_filter: entry.sub_filter.clone(),
        level: None,
        signer: None,
        algorithm: None,
        claimed_time: entry.claimed_time.clone(),
        reason: entry.reason.clone(),
        location: entry.location.clone(),
        proof_of_existence: None,
        timestamp: None,
        certificate_path: Vec::new(),
        revocation: Vec::new(),
        covers_whole_document: entry.covers_whole_file(length),
        modifications: Modifications { level: ModificationLevel::None, details: Vec::new() },
        certification: entry.certification,
        lock: entry.lock.clone(),
        errors: Vec::new(),
        warnings: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_signature(
    bytes: &[u8],
    entry: &SignatureEntry,
    locks: &[FieldLock],
    certification: Option<DocMdpPermission>,
    first: bool,
    document_proof: Option<SystemTime>,
    stored_certificates: &[Certificate],
    evidence: &EvidencePool,
    _document: &lopdf::Document,
    entries: &[SignatureEntry],
    proofs: &[(usize, SystemTime)],
    now: SystemTime,
    policy: &ValidationPolicy,
) -> SignatureReport {
    let mut report = base_report(entry, bytes.len());
    let mut indeterminate = Vec::new();
    if !entry.problems.is_empty() {
        report.indication = Indication::Failed;
        report.errors.extend(entry.problems.iter().cloned());
        return report;
    }
    let pades = entry.sub_filter.as_deref() == Some("ETSI.CAdES.detached");
    if !pades && entry.sub_filter.as_deref() != Some("adbe.pkcs7.detached") {
        report.indication = Indication::Failed;
        report.errors.push(format!("the sub-filter {:?} is not supported", entry.sub_filter));
        return report;
    }
    if entry.certification.is_some() && !first {
        report.errors.push("a certification signature must be the first signature".into());
    }

    // Integrity and the signature itself.
    let parsed = match ParsedCms::parse(&entry.contents) {
        Ok(parsed) => parsed,
        Err(error) => {
            report.indication = Indication::Failed;
            report.errors.push(error.to_string());
            return report;
        }
    };
    let digest = match DigestAlgorithm::from_oid(&parsed.signer.digest_alg.oid) {
        Ok(digest) => digest,
        Err(error) => {
            report.indication = Indication::Failed;
            report.errors.push(error.to_string());
            return report;
        }
    };
    let document_digest = range_digest(bytes, entry.byte_range, digest);
    let verified = match parsed.verify(
        Some(&document_digest),
        stored_certificates,
        CertificateBinding::V2,
        &policy.algorithms,
    ) {
        Ok(verified) => verified,
        Err(error) => {
            report.indication = Indication::Failed;
            report.errors.push(format!("the signature does not verify: {error}"));
            return report;
        }
    };
    report.signer = Some(CertificateSummary::of(&verified.certificate));
    report.algorithm = Some(verified.algorithm.name());
    if verified.has_signing_time_attribute && pades {
        report.warnings.push("a CMS signing-time attribute is present, which PAdES forbids".into());
    }

    // Signature time-stamp: proof of existence of the signature value.
    let tokens = parsed.unsigned_values(oid::SIGNATURE_TIME_STAMP);
    let mut signature_proof = None;
    let token_control = document_proof.unwrap_or(now);
    let mut token_path = None;
    if let Some(token) = tokens.first() {
        let token = token.to_der().unwrap_or_default();
        let signature_value = parsed.signature_value().to_vec();
        let (summary, path) = check_timestamp(
            &token,
            &|digest| digest.digest(&signature_value),
            stored_certificates,
            token_control,
            now,
            evidence,
            policy,
        );
        if summary.indication == Indication::Passed {
            signature_proof = summary.time;
        } else {
            report.warnings.push(format!(
                "the signature time-stamp is not usable: {}",
                summary.errors.join("; ")
            ));
        }
        token_path = path;
        report.timestamp = Some(summary);
    }
    let proof = [signature_proof, document_proof].into_iter().flatten().min();
    report.proof_of_existence = proof;
    let control = proof.unwrap_or(now);

    // The signer's certificate path at the proof of existence.
    let mut pool = parsed.certificates.clone();
    pool.extend_from_slice(stored_certificates);
    let path = check_path(
        &verified.certificate,
        &pool,
        Purpose::DocumentSigning,
        control,
        now,
        evidence,
        policy,
    );
    report.certificate_path = path.path.iter().map(subject).collect();
    report.revocation = path.revocation.clone();
    report.errors.extend(path.errors.iter().cloned());
    indeterminate.extend(path.indeterminate.iter().cloned());
    report.warnings.extend(path.warnings.iter().cloned());

    // What changed afterwards.
    let allowed = match certification {
        Some(DocMdpPermission::NoChanges) => ModificationLevel::ValidationData,
        Some(DocMdpPermission::FormFilling) => ModificationLevel::FormFilling,
        Some(DocMdpPermission::Annotations) => ModificationLevel::Annotations,
        None => policy.uncertified_allows,
    };
    match analyse(bytes, entry.revision_end, locks) {
        Ok(modifications) => {
            if modifications.level > allowed {
                report.errors.push(format!(
                    "the document was modified after signing beyond what is allowed: {}",
                    modifications.details.join("; ")
                ));
            }
            report.modifications = modifications;
        }
        Err(error) => report.errors.push(error.to_string()),
    }

    report.indication = if !report.errors.is_empty() {
        Indication::Failed
    } else if !indeterminate.is_empty() {
        report.errors.extend(indeterminate);
        Indication::Indeterminate
    } else {
        Indication::Passed
    };

    // The PAdES baseline level the signature reaches.
    if pades && report.indication == Indication::Passed && !verified.has_signing_time_attribute {
        let mut level = Level::BB;
        if proof.is_some() {
            level = Level::BT;
            let timestamp_embedded = token_path.as_ref().is_none_or(|path| path.fully_embedded);
            if path.fully_embedded && timestamp_embedded && !path.revocation.is_empty() {
                level = Level::BLT;
                let archived = entries.iter().any(|later| {
                    later.kind == EntryKind::DocumentTimestamp
                        && later.revision_end > entry.revision_end
                        && proofs.iter().any(|(end, _)| *end == later.revision_end)
                        && lopdf::Document::load_mem(&bytes[..later.byte_range[1]])
                            .map(|covered| {
                                let stored = dss::read(&covered);
                                path.path.iter().all(|certificate| {
                                    certificate
                                        .to_der()
                                        .is_ok_and(|der| stored.certificates.contains(&der))
                                        || policy.trust.is_anchor(certificate)
                                })
                            })
                            .unwrap_or(false)
                });
                if archived {
                    level = Level::BLTA;
                }
            }
        }
        report.level = Some(level);
    }
    report
}
