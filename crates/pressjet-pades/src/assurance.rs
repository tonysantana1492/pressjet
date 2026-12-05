//! Checks the configured issuer path and the ETSI statements used by qualified signing profiles.

use std::time::SystemTime;

use const_oid::ObjectIdentifier;
use der::{
    Any, Decode, Encode, Sequence,
    asn1::{PrintableStringRef, Utf8StringRef},
};

use crate::chain::{Purpose, build_path, verify_path};
use crate::cms::{CertificateBinding, ParsedCms};
use crate::provider::read_certificates;
use crate::{AlgorithmPolicy, Certificate, Error, Result, TrustStore};
use crate::{DigestAlgorithm, PreparedPdf};

const STATEMENTS: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.1.3");
const COMPLIANCE: ObjectIdentifier = ObjectIdentifier::new_unwrap("0.4.0.1862.1.1");
const QSCD: ObjectIdentifier = ObjectIdentifier::new_unwrap("0.4.0.1862.1.4");
const TYPE: ObjectIdentifier = ObjectIdentifier::new_unwrap("0.4.0.1862.1.6");
const ESIGN: ObjectIdentifier = ObjectIdentifier::new_unwrap("0.4.0.1862.1.6.1");

#[derive(Sequence)]
struct QcStatement {
    id: ObjectIdentifier,
    info: Option<Any>,
}

fn qualified_signing_leaf(leaf: &Certificate) -> bool {
    let mut extensions = leaf
        .tbs_certificate()
        .extensions()
        .into_iter()
        .flatten()
        .filter(|extension| extension.extn_id == STATEMENTS);
    let Some(extension) = extensions.next() else { return false };
    if extensions.next().is_some() {
        return false;
    }
    let Ok(statements) = Vec::<QcStatement>::from_der(extension.extn_value.as_bytes()) else {
        return false;
    };
    let single = |oid| {
        let mut entries = statements.iter().filter(|statement| statement.id == oid);
        let entry = entries.next()?;
        entries.next().is_none().then_some(entry)
    };
    single(COMPLIANCE).is_some_and(|statement| statement.info.is_none())
        && single(QSCD).is_some_and(|statement| statement.info.is_none())
        && single(TYPE)
            .and_then(|statement| statement.info.as_ref())
            .and_then(|info| info.decode_as::<Vec<ObjectIdentifier>>().ok())
            .is_some_and(|types| types == [ESIGN])
}

/// Checks the presented certificate at the current time against the provider's approved
/// deployment anchors. Qualified mode additionally requires explicit signed leaf statements
/// for qualification, a qualified creation device, and electronic signature use.
pub fn verify_signing_credential(
    leaf: &[u8],
    chain: &[Vec<u8>],
    trust: &TrustStore,
    qualified: bool,
) -> Result<()> {
    let [leaf]: [Certificate; 1] = read_certificates(leaf)?
        .try_into()
        .map_err(|_| Error::Certificate("expected one signer certificate".into()))?;
    let pool: Vec<_> = chain
        .iter()
        .map(|item| read_certificates(item))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    if qualified && !qualified_signing_leaf(&leaf) {
        return Err(Error::Certificate(
            "qualified signing statements are missing or invalid".into(),
        ));
    }
    let policy = AlgorithmPolicy::default();
    let path = build_path(&leaf, &pool, trust, &policy)?;
    if path.len() < 2 {
        return Err(Error::Certificate("the signer must be issued by an approved provider".into()));
    }
    verify_path(&path, SystemTime::now(), Purpose::DocumentSigning, &policy)
}

/// Verify an externally issued detached CMS against the saved PDF byte range and approved issuer.
pub fn finish_hosted_signature(
    prepared: PreparedPdf,
    cms: &[u8],
    expected_name: &str,
    trust: &TrustStore,
    qualified: bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let parsed = ParsedCms::parse(cms)?;
    if parsed.content()?.is_some() {
        return Err(Error::Certificate("expected a detached signature".into()));
    }
    let digest = prepared.digest(DigestAlgorithm::Sha256);
    let verified =
        parsed.verify(Some(&digest), &[], CertificateBinding::V2, &AlgorithmPolicy::default())?;
    let certificate = verified.certificate;
    let values = |id| {
        certificate
            .tbs_certificate()
            .subject()
            .as_ref()
            .iter()
            .flat_map(x509_cert::name::RelativeDistinguishedName::iter)
            .filter(|attribute| attribute.oid == id)
            .filter_map(|attribute| {
                attribute
                    .value
                    .decode_as::<Utf8StringRef>()
                    .map(|value| value.as_str().to_owned())
                    .ok()
                    .or_else(|| {
                        attribute
                            .value
                            .decode_as::<PrintableStringRef>()
                            .ok()
                            .map(|value| value.as_str().to_owned())
                    })
            })
            .collect::<Vec<_>>()
    };
    let given = values(ObjectIdentifier::new_unwrap("2.5.4.42"));
    let family = values(ObjectIdentifier::new_unwrap("2.5.4.4"));
    let names = if given.is_empty() || family.is_empty() {
        values(ObjectIdentifier::new_unwrap("2.5.4.3"))
    } else {
        vec![format!("{} {}", given.join(" "), family.join(" "))]
    };
    let normalize =
        |value: &str| value.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    if verified.algorithm.digest != DigestAlgorithm::Sha256
        || !matches!(names.as_slice(),[name] if normalize(name)==normalize(expected_name))
    {
        return Err(Error::Certificate("certificate does not match the assigned signer".into()));
    }
    let leaf = certificate.to_der()?;
    let chain = parsed
        .certificates
        .iter()
        .filter(|item| **item != certificate)
        .map(Encode::to_der)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    verify_signing_credential(&leaf, &chain, trust, qualified)?;
    Ok((prepared.embed(cms)?, leaf))
}
