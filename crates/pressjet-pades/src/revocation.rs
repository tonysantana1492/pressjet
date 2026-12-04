//! Revocation evidence: OCSP (RFC 6960) and CRLs (RFC 5280, section 5), fetched or embedded.
//!
//! Each check verifies who produced the evidence, that it is about this certificate, and when it
//! applies. Freshness relative to a validation time is decided by the validator.

use std::time::SystemTime;

use der::asn1::{Null, OctetString};
use der::{Decode, Encode};
use sha1::{Digest as _, Sha1};
use x509_cert::Certificate;
use x509_cert::crl::CertificateList;
use x509_cert::ext::pkix::name::{DistributionPointName, GeneralName};
use x509_cert::ext::pkix::{AuthorityInfoAccessSyntax, CrlDistributionPoints};
use x509_ocsp::{
    BasicOcspResponse, CertId, CertStatus, OcspRequest, OcspResponse, OcspResponseStatus, Request,
    ResponderId, TbsRequest, Version,
};

use crate::algorithm::{AlgorithmPolicy, DigestAlgorithm, SignatureAlgorithm, oid};
use crate::chain::{Purpose, extension, signed_by, subject, verify_path};
use crate::error::{Error, Result};
use crate::key::PublicKey;
use crate::transport::Transport;

/// A certificate's revocation status at some time.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum Status {
    Good,
    Revoked {
        #[serde(serialize_with = "crate::report::serialize_time")]
        at: SystemTime,
    },
    Unknown,
}

/// What a verified OCSP response or CRL says about one certificate.
#[derive(Clone, Debug)]
pub struct Evidence {
    pub status: Status,
    pub this_update: SystemTime,
    pub next_update: Option<SystemTime>,
    /// When the responder produced the answer (OCSP) or the CRL was issued.
    pub produced_at: SystemTime,
    /// The OCSP responder or CRL issuer certificate, for its own chain checks.
    pub signer: Certificate,
    pub kind: EvidenceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum EvidenceKind {
    #[serde(rename = "OCSP")]
    Ocsp,
    #[serde(rename = "CRL")]
    Crl,
}

fn sha1(bytes: &[u8]) -> Vec<u8> {
    Sha1::digest(bytes).to_vec()
}

/// The CertID of `certificate`. OCSP responders commonly answer only SHA-1 CertIDs; the hash
/// only names the issuer here, it signs nothing.
pub(crate) fn cert_id(certificate: &Certificate, issuer: &Certificate) -> Result<CertId> {
    let key = issuer
        .tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .ok_or_else(|| Error::Certificate("the issuer key has unused bits".into()))?;
    Ok(CertId {
        hash_algorithm: spki::AlgorithmIdentifierOwned {
            oid: oid::SHA1,
            parameters: Some(der::Any::encode_from(&Null)?),
        },
        issuer_name_hash: OctetString::new(sha1(&issuer.tbs_certificate().subject().to_der()?))?,
        issuer_key_hash: OctetString::new(sha1(key))?,
        serial_number: certificate.tbs_certificate().serial_number().clone(),
    })
}

/// A DER OCSP request for `certificate`.
pub fn ocsp_request(certificate: &Certificate, issuer: &Certificate) -> Result<Vec<u8>> {
    let request = OcspRequest {
        tbs_request: TbsRequest {
            version: Version::V1,
            requestor_name: None,
            request_list: vec![Request {
                req_cert: cert_id(certificate, issuer)?,
                single_request_extensions: None,
            }],
            request_extensions: None,
        },
        optional_signature: None,
    };
    Ok(request.to_der()?)
}

fn matches_cert_id(id: &CertId, certificate: &Certificate, issuer: &Certificate) -> Result<bool> {
    if &id.serial_number != certificate.tbs_certificate().serial_number() {
        return Ok(false);
    }
    let key = issuer
        .tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .unwrap_or_default();
    let name = issuer.tbs_certificate().subject().to_der()?;
    let (name_hash, key_hash) = match id.hash_algorithm.oid {
        oid::SHA1 => (sha1(&name), sha1(key)),
        other => {
            let digest = DigestAlgorithm::from_oid(&other)?;
            (digest.digest(&name), digest.digest(key))
        }
    };
    Ok(id.issuer_name_hash.as_bytes() == name_hash && id.issuer_key_hash.as_bytes() == key_hash)
}

fn responder_matches(id: &ResponderId, candidate: &Certificate) -> bool {
    match id {
        ResponderId::ByName(name) => candidate.tbs_certificate().subject() == name,
        ResponderId::ByKey(hash) => candidate
            .tbs_certificate()
            .subject_public_key_info()
            .subject_public_key
            .as_bytes()
            .is_some_and(|key| sha1(key) == hash.as_bytes()),
    }
}

fn generalized(time: &x509_ocsp::OcspGeneralizedTime) -> SystemTime {
    time.0.to_system_time()
}

/// Verifies an OCSP response about `certificate`. The responder must be the issuer itself, or a
/// certificate the issuer signed for OCSP signing (RFC 6960, 4.2.2.2).
pub fn check_ocsp(
    response: &[u8],
    certificate: &Certificate,
    issuer: &Certificate,
    policy: &AlgorithmPolicy,
) -> Result<Evidence> {
    let invalid = |reason: &str| Error::Revocation(format!("OCSP: {reason}"));
    let response = OcspResponse::from_der(response).map_err(|_| invalid("not an OCSPResponse"))?;
    if response.response_status != OcspResponseStatus::Successful {
        return Err(invalid(&format!("the responder answered {:?}", response.response_status)));
    }
    let bytes = response.response_bytes.ok_or_else(|| invalid("no response bytes"))?;
    if bytes.response_type != oid::OCSP_BASIC {
        return Err(invalid("not a basic response"));
    }
    let basic = BasicOcspResponse::from_der(bytes.response.as_bytes())
        .map_err(|_| invalid("malformed basic response"))?;
    let data = &basic.tbs_response_data;
    let produced_at = generalized(&data.produced_at);

    let embedded = basic.certs.clone().unwrap_or_default();
    let signer = if responder_matches(&data.responder_id, issuer) {
        issuer.clone()
    } else {
        let delegated = embedded
            .iter()
            .find(|candidate| responder_matches(&data.responder_id, candidate))
            .ok_or_else(|| invalid("the responder's certificate is not available"))?;
        if delegated.tbs_certificate().issuer() != issuer.tbs_certificate().subject() {
            return Err(invalid(
                "the delegated responder was not issued by the certificate's issuer",
            ));
        }
        signed_by(delegated, issuer, policy)?;
        verify_path(std::slice::from_ref(delegated), produced_at, Purpose::OcspSigning, policy)
            .map_err(|error| invalid(&error.to_string()))?;
        delegated.clone()
    };

    // The responder signs with a key whose usage, when declared, allows digital signatures.
    if let Some((_, usage)) = extension::<x509_cert::ext::pkix::KeyUsage>(&signer)?
        && !usage.0.contains(x509_cert::ext::pkix::KeyUsages::DigitalSignature)
    {
        return Err(invalid("the responder's key usage does not allow signing responses"));
    }
    let algorithm = SignatureAlgorithm::from_identifier(&basic.signature_algorithm, None)?;
    let signature =
        basic.signature.as_bytes().ok_or_else(|| invalid("a signature with unused bits"))?;
    PublicKey::from_spki(signer.tbs_certificate().subject_public_key_info())?
        .verify_message(algorithm, &data.to_der()?, signature, policy)
        .map_err(|error| match error {
            Error::Policy(reason) => Error::Policy(reason),
            _ => invalid("the response signature does not verify"),
        })?;

    let mut single = None;
    for candidate in &data.responses {
        if matches_cert_id(&candidate.cert_id, certificate, issuer)? {
            single = Some(candidate);
            break;
        }
    }
    let single = single.ok_or_else(|| invalid("the response is about another certificate"))?;
    let status = match &single.cert_status {
        CertStatus::Good(_) => Status::Good,
        CertStatus::Revoked(info) => Status::Revoked { at: generalized(&info.revocation_time) },
        CertStatus::Unknown(_) => Status::Unknown,
    };
    Ok(Evidence {
        status,
        this_update: generalized(&single.this_update),
        next_update: single.next_update.as_ref().map(generalized),
        produced_at,
        signer,
        kind: EvidenceKind::Ocsp,
    })
}

/// Critical CRL extensions this crate evaluates. A CRL with any other critical extension, such as
/// a delta CRL indicator or an issuing distribution point, is refused rather than misread.
const CRL_UNDERSTOOD: [&str; 2] = ["2.5.29.20", "2.5.29.35"];

/// Verifies a CRL and looks up `certificate` in it.
pub fn check_crl(
    crl: &[u8],
    certificate: &Certificate,
    issuer: &Certificate,
    policy: &AlgorithmPolicy,
) -> Result<Evidence> {
    let invalid = |reason: &str| Error::Revocation(format!("CRL: {reason}"));
    let list: CertificateList =
        CertificateList::from_der(crl).map_err(|_| invalid("not a DER CRL"))?;
    let tbs = &list.tbs_cert_list;
    if &tbs.issuer != certificate.tbs_certificate().issuer()
        || tbs.issuer != *issuer.tbs_certificate().subject()
    {
        return Err(invalid("issued by someone else"));
    }
    for extension in tbs.crl_extensions.iter().flatten() {
        if extension.critical && !CRL_UNDERSTOOD.contains(&extension.extn_id.to_string().as_str()) {
            return Err(invalid(&format!("unsupported critical extension {}", extension.extn_id)));
        }
    }
    if let Some((_, usage)) = extension::<x509_cert::ext::pkix::KeyUsage>(issuer)?
        && !usage.0.contains(x509_cert::ext::pkix::KeyUsages::CRLSign)
    {
        return Err(invalid("the issuer may not sign CRLs"));
    }
    let algorithm = SignatureAlgorithm::from_identifier(&list.signature_algorithm, None)?;
    let signature =
        list.signature.as_bytes().ok_or_else(|| invalid("a signature with unused bits"))?;
    PublicKey::from_spki(issuer.tbs_certificate().subject_public_key_info())?
        .verify_message(algorithm, &tbs.to_der()?, signature, policy)
        .map_err(|error| match error {
            Error::Policy(reason) => Error::Policy(reason),
            _ => invalid("the CRL signature does not verify"),
        })?;
    let serial = certificate.tbs_certificate().serial_number();
    let status = tbs
        .revoked_certificates
        .iter()
        .flatten()
        .find(|entry| entry.serial_number.as_bytes() == serial.as_bytes())
        .map_or(Status::Good, |entry| Status::Revoked {
            at: entry.revocation_date.to_system_time(),
        });
    let this_update = tbs.this_update.to_system_time();
    Ok(Evidence {
        status,
        this_update,
        next_update: tbs.next_update.as_ref().map(x509_cert::time::Time::to_system_time),
        produced_at: this_update,
        signer: issuer.clone(),
        kind: EvidenceKind::Crl,
    })
}

/// The URLs of a certificate's authority information access entries for `method`.
fn access_urls(certificate: &Certificate, method: const_oid::ObjectIdentifier) -> Vec<String> {
    let Ok(Some((_, access))) = extension::<AuthorityInfoAccessSyntax>(certificate) else {
        return Vec::new();
    };
    access
        .0
        .iter()
        .filter(|description| description.access_method == method)
        .filter_map(|description| match &description.access_location {
            GeneralName::UniformResourceIdentifier(uri) => Some(uri.to_string()),
            _ => None,
        })
        .collect()
}

pub fn ocsp_urls(certificate: &Certificate) -> Vec<String> {
    access_urls(certificate, oid::AD_OCSP)
}

pub fn issuer_urls(certificate: &Certificate) -> Vec<String> {
    access_urls(certificate, oid::AD_CA_ISSUERS)
}

pub fn crl_urls(certificate: &Certificate) -> Vec<String> {
    let Ok(Some((_, points))) = extension::<CrlDistributionPoints>(certificate) else {
        return Vec::new();
    };
    points
        .0
        .iter()
        .filter_map(|point| match &point.distribution_point {
            Some(DistributionPointName::FullName(names)) => Some(names),
            _ => None,
        })
        .flatten()
        .filter_map(|name| match name {
            GeneralName::UniformResourceIdentifier(uri) => Some(uri.to_string()),
            _ => None,
        })
        .collect()
}

/// Fetches revocation evidence for one certificate.
pub trait RevocationSource: Send + Sync {
    /// A DER OCSPResponse for `certificate`, or an error.
    fn ocsp(&self, certificate: &Certificate, issuer: &Certificate) -> Result<Vec<u8>>;
    /// A DER CRL covering `certificate`, or an error.
    fn crl(&self, certificate: &Certificate) -> Result<Vec<u8>>;
}

/// Fetches from the URLs in the certificates, through a transport and its destination rules.
pub struct OnlineSource<T> {
    pub transport: T,
}

impl<T: Transport> RevocationSource for OnlineSource<T> {
    fn ocsp(&self, certificate: &Certificate, issuer: &Certificate) -> Result<Vec<u8>> {
        let request = ocsp_request(certificate, issuer)?;
        let mut last =
            Error::Revocation(format!("{} names no OCSP responder", subject(certificate)));
        for url in ocsp_urls(certificate) {
            match self.transport.post(&url, "application/ocsp-request", &[], &request) {
                Ok(response) => match response.into_success("the OCSP responder") {
                    Ok(body) => return Ok(body),
                    Err(error) => last = error,
                },
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn crl(&self, certificate: &Certificate) -> Result<Vec<u8>> {
        let mut last = Error::Revocation(format!("{} names no CRL", subject(certificate)));
        for url in crl_urls(certificate) {
            match self.transport.get(&url, &[]) {
                Ok(response) => match response.into_success("the CRL distribution point") {
                    Ok(body) => return Ok(body),
                    Err(error) => last = error,
                },
                Err(error) => last = error,
            }
        }
        Err(last)
    }
}

/// Whether `certificate` declares that its OCSP responses need no revocation check of their own.
pub fn has_no_check(certificate: &Certificate) -> bool {
    certificate
        .tbs_certificate()
        .extensions()
        .into_iter()
        .flatten()
        .any(|extension| extension.extn_id == oid::OCSP_NOCHECK)
}
