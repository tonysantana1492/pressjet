//! Certificate path building and validation (RFC 5280, section 6, without policy processing).
//!
//! A path runs from the end-entity certificate to a trust anchor. Each link's signature, validity
//! period, CA constraints and key usage are checked at a validation time; revocation is checked
//! separately because its evidence depends on that time (see [`crate::validate`]).

use std::collections::HashSet;
use std::time::SystemTime;

use der::{Decode, Encode};
use x509_cert::Certificate;
use x509_cert::ext::pkix::{
    AuthorityKeyIdentifier, BasicConstraints, ExtendedKeyUsage, KeyUsage, KeyUsages,
    SubjectKeyIdentifier,
};

use crate::algorithm::{AlgorithmPolicy, SignatureAlgorithm, oid};
use crate::error::{Error, Result};
use crate::key::PublicKey;
use crate::provider::read_certificates;

/// Paths longer than this are refused.
const MAXIMUM_DEPTH: usize = 10;

/// Certificates the deployment trusts as roots of signer, time-stamp and OCSP paths.
#[derive(Clone, Debug, Default)]
pub struct TrustStore {
    anchors: Vec<Certificate>,
}

impl TrustStore {
    pub fn new(anchors: Vec<Certificate>) -> Self {
        Self { anchors }
    }

    /// Reads PEM (any number of certificates) or a single DER certificate.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Ok(Self { anchors: read_certificates(bytes)? })
    }

    pub fn add(&mut self, certificate: Certificate) {
        if !self.anchors.contains(&certificate) {
            self.anchors.push(certificate);
        }
    }

    pub fn anchors(&self) -> &[Certificate] {
        &self.anchors
    }

    pub fn is_anchor(&self, certificate: &Certificate) -> bool {
        self.anchors.contains(certificate)
    }

    pub fn is_empty(&self) -> bool {
        self.anchors.is_empty()
    }
}

/// What the end-entity certificate of a path is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A document signature: key usage, when present, must allow digital signatures or
    /// non-repudiation.
    DocumentSigning,
    /// An RFC 3161 time-stamp authority: extended key usage must name time stamping.
    Timestamping,
    /// A delegated OCSP responder: extended key usage must name OCSP signing.
    OcspSigning,
    /// A certificate revocation list issuer: key usage, when present, must allow CRL signing.
    CrlSigning,
}

/// Extensions this crate understands well enough to accept when they are critical.
const UNDERSTOOD: [&str; 9] = [
    "2.5.29.15", // key usage
    "2.5.29.19", // basic constraints
    "2.5.29.37", // extended key usage
    "2.5.29.17", // subject alternative name
    "2.5.29.32", // certificate policies (not processed: no policy is required)
    "2.5.29.35", // authority key identifier
    "2.5.29.14", // subject key identifier
    "2.5.29.54", // inhibit anyPolicy (no policy processing)
    "2.5.29.36", // policy constraints (no policy processing)
];

pub(crate) fn extension<'a, T: Decode<'a> + const_oid::AssociatedOid>(
    certificate: &'a Certificate,
) -> Result<Option<(bool, T)>> {
    certificate
        .tbs_certificate()
        .get_extension::<T>()
        .map_err(|_| Error::Certificate(format!("the extension {} is malformed", T::OID)))
}

pub fn subject(certificate: &Certificate) -> String {
    certificate.tbs_certificate().subject().to_string()
}

fn time_of(time: &x509_cert::time::Time) -> SystemTime {
    time.to_system_time()
}

/// Whether `issuer` signed `certificate`, under `policy`.
pub fn signed_by(
    certificate: &Certificate,
    issuer: &Certificate,
    policy: &AlgorithmPolicy,
) -> Result<()> {
    let algorithm = SignatureAlgorithm::from_identifier(certificate.signature_algorithm(), None)?;
    let key = PublicKey::from_spki(issuer.tbs_certificate().subject_public_key_info())?;
    let signature = certificate
        .signature()
        .as_bytes()
        .ok_or_else(|| Error::Certificate("the certificate signature has unused bits".into()))?;
    key.verify_message(algorithm, &certificate.tbs_certificate().to_der()?, signature, policy)
        .map_err(|error| match error {
            Error::Policy(reason) => Error::Policy(reason),
            _ => Error::Certificate(format!(
                "the signature of {} does not verify",
                subject(certificate)
            )),
        })
}

fn key_ids_compatible(certificate: &Certificate, issuer: &Certificate) -> bool {
    let authority = extension::<AuthorityKeyIdentifier>(certificate).ok().flatten();
    let subject = extension::<SubjectKeyIdentifier>(issuer).ok().flatten();
    match (authority.and_then(|(_, id)| id.key_identifier), subject) {
        (Some(expected), Some((_, found))) => expected == found.0,
        _ => true,
    }
}

fn is_self_issued(certificate: &Certificate) -> bool {
    certificate.tbs_certificate().subject() == certificate.tbs_certificate().issuer()
}

/// Finds a path from `leaf` to an anchor of `trust`, through `pool`. The path starts with the
/// leaf and ends with the anchor. Signatures are verified while searching, so a forged or
/// substituted intermediate with the right name is never chosen.
pub fn build_path(
    leaf: &Certificate,
    pool: &[Certificate],
    trust: &TrustStore,
    policy: &AlgorithmPolicy,
) -> Result<Vec<Certificate>> {
    if trust.is_anchor(leaf) {
        return Ok(vec![leaf.clone()]);
    }
    let mut path = vec![leaf.clone()];
    let mut visited = HashSet::new();
    if search(&mut path, pool, trust, policy, &mut visited) {
        Ok(path)
    } else {
        Err(Error::Certificate(format!("no path from {} to a trusted anchor", subject(leaf))))
    }
}

fn search(
    path: &mut Vec<Certificate>,
    pool: &[Certificate],
    trust: &TrustStore,
    policy: &AlgorithmPolicy,
    visited: &mut HashSet<Vec<u8>>,
) -> bool {
    if path.len() > MAXIMUM_DEPTH {
        return false;
    }
    let current = path.last().expect("a non-empty path").clone();
    let issuer_name = current.tbs_certificate().issuer();
    let candidates =
        trust.anchors().iter().map(|anchor| (true, anchor)).chain(pool.iter().map(|c| (false, c)));
    for (is_anchor, candidate) in candidates {
        if candidate.tbs_certificate().subject() != issuer_name
            || !key_ids_compatible(&current, candidate)
            || signed_by(&current, candidate, policy).is_err()
        {
            continue;
        }
        if is_anchor {
            path.push(candidate.clone());
            return true;
        }
        let Ok(der) = candidate.to_der() else { continue };
        if is_self_issued(candidate) || !visited.insert(der) {
            continue;
        }
        path.push(candidate.clone());
        if search(path, pool, trust, policy, visited) {
            return true;
        }
        path.pop();
    }
    false
}

/// Checks a path built by [`build_path`] at `time`.
pub fn verify_path(
    path: &[Certificate],
    time: SystemTime,
    purpose: Purpose,
    policy: &AlgorithmPolicy,
) -> Result<()> {
    let leaf = path.first().ok_or_else(|| Error::Certificate("an empty path".into()))?;
    for (index, certificate) in path.iter().enumerate() {
        let validity = certificate.tbs_certificate().validity();
        if time < time_of(&validity.not_before) {
            return Err(Error::Certificate(format!("{} is not yet valid", subject(certificate))));
        }
        if time > time_of(&validity.not_after) {
            return Err(Error::Certificate(format!("{} has expired", subject(certificate))));
        }
        for extension in certificate.tbs_certificate().extensions().into_iter().flatten() {
            let known = UNDERSTOOD.contains(&extension.extn_id.to_string().as_str())
                || extension.extn_id == oid::OCSP_NOCHECK;
            if extension.critical && !known {
                return Err(Error::Certificate(format!(
                    "{} has an unsupported critical extension {}",
                    subject(certificate),
                    extension.extn_id
                )));
            }
        }
        let key = PublicKey::from_spki(certificate.tbs_certificate().subject_public_key_info())?;
        policy.check_key(key.kind())?;

        if index > 0 {
            // An issuer: it must be a CA allowed to sign certificates, within its path length.
            let constraints = extension::<BasicConstraints>(certificate)?;
            let Some((_, constraints)) = constraints.filter(|(_, found)| found.ca) else {
                return Err(Error::Certificate(format!("{} is not a CA", subject(certificate))));
            };
            if let Some(limit) = constraints.path_len_constraint {
                // Intermediates below this issuer, not counting the leaf or self-issued ones.
                let below = path[1..index].iter().filter(|c| !is_self_issued(c)).count();
                if below > usize::from(limit) {
                    return Err(Error::Certificate(format!(
                        "{} allows a shorter path",
                        subject(certificate)
                    )));
                }
            }
            if let Some((_, usage)) = extension::<KeyUsage>(certificate)?
                && !usage.0.contains(KeyUsages::KeyCertSign)
            {
                return Err(Error::Certificate(format!(
                    "{} may not sign certificates",
                    subject(certificate)
                )));
            }
        }
        if index + 1 < path.len() {
            signed_by(certificate, &path[index + 1], policy)?;
        }
    }

    let usage = extension::<KeyUsage>(leaf)?.map(|(_, usage)| usage.0);
    let extended =
        extension::<ExtendedKeyUsage>(leaf)?.map(|(critical, usage)| (critical, usage.0));
    match purpose {
        Purpose::DocumentSigning => {
            if usage.is_some_and(|usage| {
                !usage.contains(KeyUsages::DigitalSignature)
                    && !usage.contains(KeyUsages::NonRepudiation)
            }) {
                return Err(Error::Certificate(
                    "the signer's key usage does not allow signing".into(),
                ));
            }
        }
        Purpose::Timestamping => {
            let Some((critical, purposes)) = extended else {
                return Err(Error::Certificate(
                    "the time-stamp certificate lacks the time-stamping purpose".into(),
                ));
            };
            // RFC 3161, 2.3: the extension is critical and names only time stamping.
            if !critical || purposes != [oid::KP_TIME_STAMPING] {
                return Err(Error::Certificate(
                    "the time-stamp certificate must have a critical time-stamping-only purpose"
                        .into(),
                ));
            }
        }
        Purpose::OcspSigning => {
            if !extended.is_some_and(|(_, purposes)| purposes.contains(&oid::KP_OCSP_SIGNING)) {
                return Err(Error::Certificate(
                    "the responder lacks the OCSP signing purpose".into(),
                ));
            }
        }
        Purpose::CrlSigning => {
            if usage.is_some_and(|usage| !usage.contains(KeyUsages::CRLSign)) {
                return Err(Error::Certificate("the CRL issuer may not sign CRLs".into()));
            }
        }
    }
    Ok(())
}

/// The certificate's validity period.
pub fn validity(certificate: &Certificate) -> (SystemTime, SystemTime) {
    let validity = certificate.tbs_certificate().validity();
    (time_of(&validity.not_before), time_of(&validity.not_after))
}
