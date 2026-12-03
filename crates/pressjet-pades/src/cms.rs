//! CMS SignedData (RFC 5652) as PAdES and CAdES use it: building the signed attributes,
//! assembling the structure once a provider signed them, adding unsigned attributes, and
//! reading and verifying a SignedData back.
//!
//! Signed attributes always carry content-type, message-digest, the ESS signing-certificate-v2
//! (RFC 5035, binding the signer certificate against substitution) and CMSAlgorithmProtection
//! (RFC 6211, binding the algorithms against substitution). PAdES forbids the CMS signing-time
//! attribute; the claimed time lives in the signature dictionary's `/M`.

use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::{CmsVersion, ContentInfo};
use cms::signed_data::{
    CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo, SignerInfos,
};
use const_oid::ObjectIdentifier;
use der::asn1::{OctetString, SetOfVec};
use der::{Any, Decode, Encode, Sequence};
use spki::AlgorithmIdentifierOwned;
use x509_cert::Certificate;
use x509_cert::attr::{Attribute, Attributes};
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::serial_number::SerialNumber;

use crate::algorithm::{AlgorithmPolicy, DigestAlgorithm, SignatureAlgorithm, oid};
use crate::error::{Error, Result};
use crate::key::PublicKey;
use crate::provider::{SigningProvider, sign_checked};

#[derive(Clone, Debug, Eq, PartialEq, Sequence)]
pub(crate) struct IssuerSerial {
    pub issuer: Vec<GeneralName>,
    pub serial_number: SerialNumber,
}

/// ESSCertIDv2 (RFC 5035). The hash algorithm is absent when it is the SHA-256 default, as DER
/// requires.
#[derive(Clone, Debug, Eq, PartialEq, Sequence)]
pub(crate) struct EssCertIdV2 {
    #[asn1(optional = "true")]
    pub hash_algorithm: Option<AlgorithmIdentifierOwned>,
    pub cert_hash: OctetString,
    #[asn1(optional = "true")]
    pub issuer_serial: Option<IssuerSerial>,
}

#[derive(Clone, Debug, Eq, PartialEq, Sequence)]
pub(crate) struct SigningCertificateV2 {
    pub certs: Vec<EssCertIdV2>,
    #[asn1(optional = "true")]
    pub policies: Option<Vec<Any>>,
}

/// ESSCertID (RFC 2634): a SHA-1 certificate hash, still common in time-stamp tokens.
#[derive(Clone, Debug, Eq, PartialEq, Sequence)]
pub(crate) struct EssCertId {
    pub cert_hash: OctetString,
    #[asn1(optional = "true")]
    pub issuer_serial: Option<IssuerSerial>,
}

#[derive(Clone, Debug, Eq, PartialEq, Sequence)]
pub(crate) struct SigningCertificate {
    pub certs: Vec<EssCertId>,
    #[asn1(optional = "true")]
    pub policies: Option<Vec<Any>>,
}

/// Which ESS signing-certificate attribute a signature may use to bind its certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateBinding {
    /// signing-certificate-v2 only, as PAdES requires.
    V2,
    /// v2, or the SHA-1 based v1 that RFC 3161 time-stamp authorities still emit. The SHA-1 hash
    /// only identifies the certificate; the token's own signature still follows the policy.
    V1OrV2,
}

/// CMSAlgorithmProtection (RFC 6211).
#[derive(Clone, Debug, Eq, PartialEq, Sequence)]
pub(crate) struct AlgorithmProtection {
    pub digest_algorithm: AlgorithmIdentifierOwned,
    #[asn1(context_specific = "1", tag_mode = "IMPLICIT", optional = "true")]
    pub signature_algorithm: Option<AlgorithmIdentifierOwned>,
    #[asn1(context_specific = "2", tag_mode = "IMPLICIT", optional = "true")]
    pub mac_algorithm: Option<AlgorithmIdentifierOwned>,
}

fn attribute<T: der::Tagged + der::EncodeValue>(
    kind: ObjectIdentifier,
    value: &T,
) -> Result<Attribute> {
    let mut values = SetOfVec::new();
    values.insert(Any::encode_from(value)?)?;
    Ok(Attribute { oid: kind, values })
}

fn single_value(attributes: &Attributes, kind: ObjectIdentifier) -> Result<Option<&Any>> {
    let mut matching = attributes.iter().filter(|attribute| attribute.oid == kind);
    let Some(found) = matching.next() else { return Ok(None) };
    if matching.next().is_some() || found.values.len() != 1 {
        return Err(Error::Encoding(format!(
            "the attribute {kind} must appear once with one value"
        )));
    }
    Ok(found.values.iter().next())
}

pub(crate) fn signing_certificate_v2(
    certificate: &Certificate,
    digest: DigestAlgorithm,
) -> Result<SigningCertificateV2> {
    let tbs = certificate.tbs_certificate();
    Ok(SigningCertificateV2 {
        certs: vec![EssCertIdV2 {
            hash_algorithm: (digest != DigestAlgorithm::Sha256).then(|| digest.identifier()),
            cert_hash: OctetString::new(digest.digest(&certificate.to_der()?))?,
            issuer_serial: Some(IssuerSerial {
                issuer: vec![GeneralName::DirectoryName(tbs.issuer().clone())],
                serial_number: tbs.serial_number().clone(),
            }),
        }],
        policies: None,
    })
}

/// A SignedData whose signed attributes are ready and whose signature is still missing: the
/// external-signing handle. Give [`PendingCms::digest`] to the remote signer and pass what it
/// returns to [`PendingCms::finish`].
#[derive(Clone, Debug)]
pub struct PendingCms {
    attributes: Attributes,
    to_be_signed_digest: Vec<u8>,
    certificate: Certificate,
    chain: Vec<Certificate>,
    algorithm: SignatureAlgorithm,
    content: Option<(ObjectIdentifier, Vec<u8>)>,
}

impl PendingCms {
    /// Builds the signed attributes over `content_digest`, the digest of the detached content
    /// (the PDF byte ranges) or of `content` when it is encapsulated.
    pub fn new(
        content_digest: &[u8],
        certificate: Certificate,
        chain: Vec<Certificate>,
        algorithm: SignatureAlgorithm,
        content: Option<(ObjectIdentifier, Vec<u8>)>,
        policy: &AlgorithmPolicy,
    ) -> Result<Self> {
        let key = PublicKey::from_spki(certificate.tbs_certificate().subject_public_key_info())?;
        policy.check(algorithm, key.kind())?;
        if content_digest.len() != algorithm.digest.output_len() {
            return Err(Error::Encoding("the content digest has the wrong length".into()));
        }
        let content_type = content.as_ref().map_or(oid::DATA, |(kind, _)| *kind);
        let mut attributes = SetOfVec::new();
        attributes.insert(attribute(oid::CONTENT_TYPE, &content_type)?)?;
        attributes
            .insert(attribute(oid::MESSAGE_DIGEST, &OctetString::new(content_digest.to_vec())?)?)?;
        attributes.insert(attribute(
            oid::SIGNING_CERTIFICATE_V2,
            &signing_certificate_v2(&certificate, algorithm.digest)?,
        )?)?;
        attributes.insert(attribute(
            oid::CMS_ALGORITHM_PROTECTION,
            &AlgorithmProtection {
                digest_algorithm: algorithm.digest.identifier(),
                signature_algorithm: Some(algorithm.identifier()?),
                mac_algorithm: None,
            },
        )?)?;
        // The signature covers the attributes encoded as a SET, not as the [0] they are stored in.
        let to_be_signed_digest = algorithm.digest.digest(&attributes.to_der()?);
        Ok(Self { attributes, to_be_signed_digest, certificate, chain, algorithm, content })
    }

    /// The digest the signer must sign with [`PendingCms::algorithm`].
    pub fn digest(&self) -> &[u8] {
        &self.to_be_signed_digest
    }

    pub fn algorithm(&self) -> SignatureAlgorithm {
        self.algorithm
    }

    /// Checks `signature` against the certificate and returns the DER ContentInfo.
    pub fn finish(self, signature: &[u8], policy: &AlgorithmPolicy) -> Result<Vec<u8>> {
        PublicKey::from_spki(self.certificate.tbs_certificate().subject_public_key_info())?
            .verify_digest(self.algorithm, &self.to_be_signed_digest, signature, policy)
            .map_err(|_| Error::Provider("the signature does not match the certificate".into()))?;
        self.assemble(signature)
    }

    pub(crate) fn assemble(self, signature: &[u8]) -> Result<Vec<u8>> {
        let tbs = self.certificate.tbs_certificate();
        let signer = SignerInfo {
            version: CmsVersion::V1,
            sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
                issuer: tbs.issuer().clone(),
                serial_number: tbs.serial_number().clone(),
            }),
            digest_alg: self.algorithm.digest.identifier(),
            signed_attrs: Some(self.attributes),
            signature_algorithm: self.algorithm.identifier()?,
            signature: OctetString::new(signature.to_vec())?,
            unsigned_attrs: None,
        };
        let mut certificates = vec![self.certificate];
        for certificate in self.chain {
            if !certificates.contains(&certificate) {
                certificates.push(certificate);
            }
        }
        let mut set = SetOfVec::new();
        for certificate in certificates {
            set.insert(CertificateChoices::Certificate(certificate))?;
        }
        let mut digests = SetOfVec::new();
        digests.insert(self.algorithm.digest.identifier())?;
        let encapsulated = match self.content {
            Some((kind, bytes)) => EncapsulatedContentInfo {
                econtent_type: kind,
                econtent: Some(Any::encode_from(&OctetString::new(bytes)?)?),
            },
            None => EncapsulatedContentInfo { econtent_type: oid::DATA, econtent: None },
        };
        let signed = SignedData {
            version: if encapsulated.econtent_type == oid::DATA {
                CmsVersion::V1
            } else {
                CmsVersion::V3
            },
            digest_algorithms: digests,
            encap_content_info: encapsulated,
            certificates: Some(CertificateSet(set)),
            crls: None,
            signer_infos: SignerInfos(SetOfVec::try_from(vec![signer])?),
        };
        Ok(ContentInfo { content_type: oid::SIGNED_DATA, content: Any::encode_from(&signed)? }
            .to_der()?)
    }
}

/// Signs a detached content digest with a provider.
pub fn sign_detached(
    content_digest: &[u8],
    provider: &dyn SigningProvider,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    let pending = PendingCms::new(
        content_digest,
        provider.certificate().clone(),
        provider.chain().to_vec(),
        provider.algorithm(),
        None,
        policy,
    )?;
    let signature = sign_checked(provider, pending.digest(), policy)?;
    pending.assemble(&signature)
}

/// Signs `content` and encapsulates it (CAdES-style attached signature), as the evidence and
/// completion-certificate files use.
pub fn sign_attached(
    content: &[u8],
    provider: &dyn SigningProvider,
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    let digest = provider.algorithm().digest.digest(content);
    let pending = PendingCms::new(
        &digest,
        provider.certificate().clone(),
        provider.chain().to_vec(),
        provider.algorithm(),
        Some((oid::DATA, content.to_vec())),
        policy,
    )?;
    let signature = sign_checked(provider, pending.digest(), policy)?;
    pending.assemble(&signature)
}

/// A decoded SignedData with exactly one signer.
#[derive(Clone, Debug)]
pub struct ParsedCms {
    pub signed_data: SignedData,
    pub signer: SignerInfo,
    pub certificates: Vec<Certificate>,
}

/// What a verified SignedData proved.
#[derive(Clone, Debug)]
pub struct VerifiedCms {
    pub certificate: Certificate,
    pub algorithm: SignatureAlgorithm,
    /// The signed attributes contain a CMS signing-time, which PAdES baseline forbids.
    pub has_signing_time_attribute: bool,
    pub has_algorithm_protection: bool,
}

impl ParsedCms {
    pub fn parse(der: &[u8]) -> Result<Self> {
        let info = ContentInfo::from_der(der)
            .map_err(|error| Error::Encoding(format!("not a DER ContentInfo: {error}")))?;
        if info.content_type != oid::SIGNED_DATA {
            return Err(Error::Encoding("the ContentInfo is not a SignedData".into()));
        }
        let signed_data: SignedData = info.content.decode_as()?;
        let mut signers = signed_data.signer_infos.0.iter();
        let signer = signers
            .next()
            .ok_or_else(|| Error::Encoding("the SignedData has no signer".into()))?
            .clone();
        if signers.next().is_some() {
            return Err(Error::Encoding("a PDF signature must have exactly one signer".into()));
        }
        let certificates = signed_data
            .certificates
            .iter()
            .flat_map(|set| set.0.iter())
            .filter_map(|choice| match choice {
                CertificateChoices::Certificate(certificate) => Some(certificate.clone()),
                _ => None,
            })
            .collect();
        Ok(Self { signed_data, signer, certificates })
    }

    /// The certificate the SignerInfo names, among those embedded and `extra`.
    pub fn signer_certificate(&self, extra: &[Certificate]) -> Result<Certificate> {
        let matches = |certificate: &Certificate| match &self.signer.sid {
            SignerIdentifier::IssuerAndSerialNumber(id) => {
                certificate.tbs_certificate().issuer() == &id.issuer
                    && certificate.tbs_certificate().serial_number() == &id.serial_number
            }
            SignerIdentifier::SubjectKeyIdentifier(id) => certificate
                .tbs_certificate()
                .get_extension::<x509_cert::ext::pkix::SubjectKeyIdentifier>()
                .ok()
                .flatten()
                .is_some_and(|(_, found)| &found == id),
        };
        self.certificates
            .iter()
            .chain(extra)
            .find(|certificate| matches(certificate))
            .cloned()
            .ok_or_else(|| Error::Certificate("the signer's certificate is not available".into()))
    }

    /// The encapsulated content, for attached signatures and time-stamp tokens.
    pub fn content(&self) -> Result<Option<Vec<u8>>> {
        self.signed_data
            .encap_content_info
            .econtent
            .as_ref()
            .map(|any| Ok(any.decode_as::<OctetString>()?.as_bytes().to_vec()))
            .transpose()
    }

    pub fn signature_value(&self) -> &[u8] {
        self.signer.signature.as_bytes()
    }

    /// Verifies the signature over its signed attributes and the attributes against
    /// `content_digest` (the detached content, or the encapsulated one when `None`).
    pub fn verify(
        &self,
        content_digest: Option<&[u8]>,
        extra_certificates: &[Certificate],
        binding: CertificateBinding,
        policy: &AlgorithmPolicy,
    ) -> Result<VerifiedCms> {
        let digest = DigestAlgorithm::from_oid(&self.signer.digest_alg.oid)?;
        policy.check_digest(digest)?;
        let algorithm =
            SignatureAlgorithm::from_identifier(&self.signer.signature_algorithm, Some(digest))?;
        if algorithm.digest != digest {
            return Err(Error::Policy("the signature and digest algorithms disagree".into()));
        }
        let attributes = self
            .signer
            .signed_attrs
            .as_ref()
            .ok_or_else(|| Error::Encoding("a signature without signed attributes".into()))?;

        let content_type = single_value(attributes, oid::CONTENT_TYPE)?
            .ok_or_else(|| Error::Encoding("the content-type attribute is missing".into()))?
            .decode_as::<ObjectIdentifier>()?;
        if content_type != self.signed_data.encap_content_info.econtent_type {
            return Err(Error::Encoding("the content-type attribute does not match".into()));
        }
        let computed = match content_digest {
            Some(given) => given.to_vec(),
            None => digest.digest(
                &self
                    .content()?
                    .ok_or_else(|| Error::Encoding("no content to verify against".into()))?,
            ),
        };
        let claimed = single_value(attributes, oid::MESSAGE_DIGEST)?
            .ok_or_else(|| Error::Encoding("the message-digest attribute is missing".into()))?
            .decode_as::<OctetString>()?;
        if claimed.as_bytes() != computed.as_slice() {
            return Err(Error::Provider("the content does not match the signed digest".into()));
        }

        let certificate = self.signer_certificate(extra_certificates)?;
        check_signing_certificate(attributes, &certificate, binding, policy)?;

        let protection = single_value(attributes, oid::CMS_ALGORITHM_PROTECTION)?;
        if let Some(protection) = protection {
            let protection: AlgorithmProtection = protection.decode_as()?;
            let signature_matches = protection.signature_algorithm.as_ref().is_some_and(|given| {
                SignatureAlgorithm::from_identifier(given, Some(digest)).ok() == Some(algorithm)
            });
            if protection.digest_algorithm.oid != digest.oid() || !signature_matches {
                return Err(Error::Policy("CMSAlgorithmProtection does not match".into()));
            }
        }

        let key = PublicKey::from_spki(certificate.tbs_certificate().subject_public_key_info())?;
        key.verify_message(
            algorithm,
            &attributes.to_der()?,
            self.signer.signature.as_bytes(),
            policy,
        )?;
        Ok(VerifiedCms {
            certificate,
            algorithm,
            has_signing_time_attribute: single_value(attributes, oid::SIGNING_TIME)?.is_some(),
            has_algorithm_protection: protection.is_some(),
        })
    }

    /// The values of an unsigned attribute, such as signature time-stamp tokens.
    pub fn unsigned_values(&self, kind: ObjectIdentifier) -> Vec<Any> {
        self.signer
            .unsigned_attrs
            .iter()
            .flat_map(|attributes| attributes.iter())
            .filter(|attribute| attribute.oid == kind)
            .flat_map(|attribute| attribute.values.iter().cloned())
            .collect()
    }

    /// Re-encodes the ContentInfo with `value` added to the unsigned attribute `kind`.
    /// Unsigned attributes are outside the signature, so the signature stays valid.
    pub fn with_unsigned(mut self, kind: ObjectIdentifier, value: Any) -> Result<Vec<u8>> {
        let mut attributes = self.signer.unsigned_attrs.take().unwrap_or_default();
        let existing = attributes.iter().position(|attribute| attribute.oid == kind);
        let mut updated: Vec<Attribute> = attributes.iter().cloned().collect();
        match existing {
            Some(index) => {
                updated[index].values.insert(value)?;
            }
            None => {
                let mut values = SetOfVec::new();
                values.insert(value)?;
                updated.push(Attribute { oid: kind, values });
            }
        }
        attributes = SetOfVec::try_from(updated)?;
        self.signer.unsigned_attrs = Some(attributes);
        self.signed_data.signer_infos = SignerInfos(SetOfVec::try_from(vec![self.signer])?);
        Ok(ContentInfo {
            content_type: oid::SIGNED_DATA,
            content: Any::encode_from(&self.signed_data)?,
        }
        .to_der()?)
    }
}

/// The ESS signing-certificate-v2 must name the certificate that verifies the signature.
fn check_signing_certificate(
    attributes: &Attributes,
    certificate: &Certificate,
    binding: CertificateBinding,
    policy: &AlgorithmPolicy,
) -> Result<()> {
    let value = single_value(attributes, oid::SIGNING_CERTIFICATE_V2)?;
    let Some(value) = value else {
        if let Some(v1) = single_value(attributes, oid::SIGNING_CERTIFICATE)?
            && binding == CertificateBinding::V1OrV2
        {
            let bound: SigningCertificate = v1.decode_as()?;
            let first = bound.certs.first().ok_or_else(|| {
                Error::Certificate("signing-certificate names no certificate".into())
            })?;
            use sha1::Digest as _;
            let hash = sha1::Sha1::digest(certificate.to_der()?);
            if first.cert_hash.as_bytes() != hash.as_slice() {
                return Err(Error::Certificate(
                    "the signer certificate does not match signing-certificate".into(),
                ));
            }
            return check_issuer_serial(first.issuer_serial.as_ref(), certificate);
        }
        if single_value(attributes, oid::SIGNING_CERTIFICATE)?.is_some() {
            return Err(Error::Policy(
                "the signing-certificate attribute uses SHA-1; signing-certificate-v2 is required"
                    .into(),
            ));
        }
        return Err(Error::Certificate("the signing-certificate-v2 attribute is missing".into()));
    };
    let bound: SigningCertificateV2 = value.decode_as()?;
    let first = bound
        .certs
        .first()
        .ok_or_else(|| Error::Certificate("signing-certificate-v2 names no certificate".into()))?;
    let digest = match &first.hash_algorithm {
        Some(identifier) => DigestAlgorithm::from_oid(&identifier.oid)?,
        None => DigestAlgorithm::Sha256,
    };
    policy.check_digest(digest)?;
    if first.cert_hash.as_bytes() != digest.digest(&certificate.to_der()?).as_slice() {
        return Err(Error::Certificate(
            "the signer certificate does not match signing-certificate-v2".into(),
        ));
    }
    check_issuer_serial(first.issuer_serial.as_ref(), certificate)
}

fn check_issuer_serial(
    issuer_serial: Option<&IssuerSerial>,
    certificate: &Certificate,
) -> Result<()> {
    if let Some(issuer_serial) = issuer_serial {
        let tbs = certificate.tbs_certificate();
        let issuer_matches = issuer_serial.issuer.iter().any(
            |name| matches!(name, GeneralName::DirectoryName(issuer) if issuer == tbs.issuer()),
        );
        if !issuer_matches || &issuer_serial.serial_number != tbs.serial_number() {
            return Err(Error::Certificate(
                "signing-certificate-v2 names a different issuer or serial".into(),
            ));
        }
    }
    Ok(())
}
