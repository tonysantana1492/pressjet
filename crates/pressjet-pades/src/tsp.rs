//! RFC 3161 time-stamps: requesting a token for a digest and verifying one.
//!
//! A token proves that its message imprint existed at `genTime`, under the time-stamp
//! authority's key. PAdES uses one over the CMS signature value (B-T) and one over whole
//! revisions (document time-stamps, B-LTA).

use std::time::{Duration, SystemTime};

use der::asn1::{Int, OctetString};
use der::{Any, Decode, Encode};
use spki::AlgorithmIdentifierOwned;
use x509_cert::Certificate;
use x509_tsp::{MessageImprint, TimeStampReq, TimeStampResp, TspVersion, TstInfo};
use zeroize::Zeroizing;

use crate::algorithm::{AlgorithmPolicy, DigestAlgorithm, oid};
use crate::cms::{CertificateBinding, ParsedCms};
use crate::error::{Error, Result};
use crate::transport::Transport;

/// Something that answers RFC 3161 requests.
pub trait TimestampAuthority: Send + Sync {
    /// Sends a DER `TimeStampReq` and returns the DER `TimeStampResp`.
    fn respond(&self, request: &[u8]) -> Result<Vec<u8>>;
}

/// A time-stamp authority reached over HTTP (RFC 3161, section 3.4).
pub struct HttpTimestampAuthority<T> {
    url: String,
    transport: T,
    /// Extra headers, such as `Authorization` for a commercial TSA. Never logged, wiped on drop.
    headers: Vec<(String, Zeroizing<String>)>,
}

impl<T: Transport> HttpTimestampAuthority<T> {
    pub fn new(url: impl Into<String>, transport: T) -> Self {
        Self { url: url.into(), transport, headers: Vec::new() }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), Zeroizing::new(value.into())));
        self
    }
}

impl<T: Transport> TimestampAuthority for HttpTimestampAuthority<T> {
    fn respond(&self, request: &[u8]) -> Result<Vec<u8>> {
        let headers: Vec<(&str, &str)> =
            self.headers.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        self.transport
            .post(&self.url, "application/timestamp-query", &headers, request)?
            .into_success("the time-stamp authority")
    }
}

/// A verified token's contents.
#[derive(Clone, Debug)]
pub struct TimestampInfo {
    pub time: SystemTime,
    pub digest: DigestAlgorithm,
    pub policy: String,
    pub serial: Vec<u8>,
    pub authority: Certificate,
    /// The certificates the token carries, for chain building.
    pub certificates: Vec<Certificate>,
}

fn positive_nonce() -> Result<Vec<u8>> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce)
        .map_err(|_| Error::Timestamp("no randomness for the nonce".into()))?;
    nonce[0] &= 0x7f;
    nonce[0] |= 0x01;
    Ok(nonce.to_vec())
}

/// Builds a request for `imprint`, a digest made with `digest`. Returns the DER and the nonce.
pub fn request(digest: DigestAlgorithm, imprint: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let nonce = positive_nonce()?;
    let request = TimeStampReq {
        version: TspVersion::V1,
        message_imprint: MessageImprint {
            hash_algorithm: AlgorithmIdentifierOwned { oid: digest.oid(), parameters: None },
            hashed_message: OctetString::new(imprint.to_vec())?,
        },
        req_policy: None,
        nonce: Some(Int::new(&nonce)?),
        cert_req: true,
        extensions: None,
    };
    Ok((request.to_der()?, nonce))
}

/// Requests a token over `imprint` and checks the answer against the request. Returns the token
/// (a DER ContentInfo) and its verified contents.
pub fn timestamp(
    authority: &dyn TimestampAuthority,
    digest: DigestAlgorithm,
    imprint: &[u8],
    policy: &AlgorithmPolicy,
) -> Result<(Vec<u8>, TimestampInfo)> {
    let (request, nonce) = request(digest, imprint)?;
    let response = authority.respond(&request)?;
    let response = TimeStampResp::from_der(&response)
        .map_err(|_| Error::Timestamp("the authority's answer is not a TimeStampResp".into()))?;
    // 0 granted, 1 granted with modifications.
    let status = response.status.status as u8;
    if status > 1 {
        return Err(Error::Timestamp(format!(
            "the authority refused the request (status {status})"
        )));
    }
    let token = response
        .time_stamp_token
        .ok_or_else(|| Error::Timestamp("the answer carries no token".into()))?
        .to_der()?;
    let (info, tst) = verify_token(&token, digest, imprint, policy)?;
    if tst.nonce.as_ref().map(Int::as_bytes) != Some(Int::new(&nonce)?.as_bytes()) {
        return Err(Error::Timestamp("the token's nonce does not match the request".into()));
    }
    Ok((token, info))
}

/// Verifies a token's signature and that it time-stamps `imprint`. The authority's certificate
/// chain is checked separately, by the validator.
pub fn verify_token(
    token: &[u8],
    digest: DigestAlgorithm,
    imprint: &[u8],
    policy: &AlgorithmPolicy,
) -> Result<(TimestampInfo, TstInfo)> {
    let cms = ParsedCms::parse(token)?;
    if cms.signed_data.encap_content_info.econtent_type != oid::TST_INFO {
        return Err(Error::Timestamp("the token does not contain a TSTInfo".into()));
    }
    let content = cms.content()?.ok_or_else(|| Error::Timestamp("the token is empty".into()))?;
    let tst = TstInfo::from_der(&content)
        .map_err(|_| Error::Timestamp("the token's TSTInfo could not be read".into()))?;
    let verified = cms.verify(None, &[], CertificateBinding::V1OrV2, policy)?;

    let token_digest = DigestAlgorithm::from_oid(&tst.message_imprint.hash_algorithm.oid)?;
    policy.check_digest(token_digest)?;
    if token_digest != digest || tst.message_imprint.hashed_message.as_bytes() != imprint {
        return Err(Error::Timestamp("the token time-stamps different data".into()));
    }
    let time = SystemTime::UNIX_EPOCH + tst.gen_time.to_unix_duration();
    let info = TimestampInfo {
        time,
        digest,
        policy: tst.policy.to_string(),
        serial: tst.serial_number.as_bytes().to_vec(),
        authority: verified.certificate,
        certificates: cms.certificates.clone(),
    };
    Ok((info, tst))
}

/// The time of a token without verifying it, for sorting and estimates.
pub fn token_time(token: &[u8]) -> Option<SystemTime> {
    let cms = ParsedCms::parse(token).ok()?;
    let tst = TstInfo::from_der(&cms.content().ok()??).ok()?;
    Some(SystemTime::UNIX_EPOCH + tst.gen_time.to_unix_duration())
}

/// The signature-time-stamp unsigned attribute value for a token.
pub(crate) fn attribute_value(token: &[u8]) -> Result<Any> {
    Ok(Any::from_der(token)?)
}

/// Allowance added to a signature reservation per expected time-stamp token, when the size of
/// the authority's tokens is not known yet.
pub const TOKEN_ALLOWANCE: usize = 12 * 1024;

/// How far a token's time may lie ahead of the validator's clock.
pub const CLOCK_SKEW: Duration = Duration::from_secs(300);
