//! Digest and signature algorithms, their identifiers, and the policy that refuses weak ones.
//!
//! Every algorithm decision goes through [`AlgorithmPolicy`]: signing refuses a provider whose key
//! or algorithm the policy rejects, and validation reports a signature, certificate, time-stamp or
//! OCSP response made with one as failed. New algorithms are added here and nowhere else.

use const_oid::ObjectIdentifier;
use der::asn1::Null;
use der::{Any, Decode, Encode, Sequence};
use sha2::{Digest, Sha256, Sha384, Sha512};
use spki::AlgorithmIdentifierOwned;

use crate::error::{Error, Result};

/// Object identifiers used across the crate.
pub mod oid {
    use const_oid::ObjectIdentifier as Oid;

    pub const SHA1: Oid = Oid::new_unwrap("1.3.14.3.2.26");
    pub const MD5: Oid = Oid::new_unwrap("1.2.840.113549.2.5");
    pub const SHA256: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.1");
    pub const SHA384: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.2");
    pub const SHA512: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.3");

    pub const RSA_ENCRYPTION: Oid = Oid::new_unwrap("1.2.840.113549.1.1.1");
    pub const MD5_WITH_RSA: Oid = Oid::new_unwrap("1.2.840.113549.1.1.4");
    pub const SHA1_WITH_RSA: Oid = Oid::new_unwrap("1.2.840.113549.1.1.5");
    pub const SHA256_WITH_RSA: Oid = Oid::new_unwrap("1.2.840.113549.1.1.11");
    pub const SHA384_WITH_RSA: Oid = Oid::new_unwrap("1.2.840.113549.1.1.12");
    pub const SHA512_WITH_RSA: Oid = Oid::new_unwrap("1.2.840.113549.1.1.13");
    pub const RSASSA_PSS: Oid = Oid::new_unwrap("1.2.840.113549.1.1.10");
    pub const MGF1: Oid = Oid::new_unwrap("1.2.840.113549.1.1.8");

    pub const EC_PUBLIC_KEY: Oid = Oid::new_unwrap("1.2.840.10045.2.1");
    pub const ECDSA_WITH_SHA1: Oid = Oid::new_unwrap("1.2.840.10045.4.1");
    pub const ECDSA_WITH_SHA256: Oid = Oid::new_unwrap("1.2.840.10045.4.3.2");
    pub const ECDSA_WITH_SHA384: Oid = Oid::new_unwrap("1.2.840.10045.4.3.3");
    pub const ECDSA_WITH_SHA512: Oid = Oid::new_unwrap("1.2.840.10045.4.3.4");
    pub const SECP256R1: Oid = Oid::new_unwrap("1.2.840.10045.3.1.7");
    pub const SECP384R1: Oid = Oid::new_unwrap("1.3.132.0.34");
    pub const SECP521R1: Oid = Oid::new_unwrap("1.3.132.0.35");

    pub const DATA: Oid = Oid::new_unwrap("1.2.840.113549.1.7.1");
    pub const SIGNED_DATA: Oid = Oid::new_unwrap("1.2.840.113549.1.7.2");
    pub const TST_INFO: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.1.4");
    pub const CONTENT_TYPE: Oid = Oid::new_unwrap("1.2.840.113549.1.9.3");
    pub const MESSAGE_DIGEST: Oid = Oid::new_unwrap("1.2.840.113549.1.9.4");
    pub const SIGNING_TIME: Oid = Oid::new_unwrap("1.2.840.113549.1.9.5");
    pub const SIGNING_CERTIFICATE: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.2.12");
    pub const SIGNING_CERTIFICATE_V2: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.2.47");
    pub const SIGNATURE_TIME_STAMP: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.2.14");
    pub const CMS_ALGORITHM_PROTECTION: Oid = Oid::new_unwrap("1.2.840.113549.1.9.52");

    pub const KP_TIME_STAMPING: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.3.8");
    pub const KP_OCSP_SIGNING: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.3.9");
    pub const OCSP_NOCHECK: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.48.1.5");
    pub const AD_OCSP: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.48.1");
    pub const OCSP_BASIC: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.48.1.1");
    pub const AD_CA_ISSUERS: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.48.2");
}

/// A message digest the policy can allow. SHA-1 and MD5 are recognised only to be refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum DigestAlgorithm {
    #[serde(rename = "SHA-256")]
    Sha256,
    #[serde(rename = "SHA-384")]
    Sha384,
    #[serde(rename = "SHA-512")]
    Sha512,
}

impl DigestAlgorithm {
    pub fn oid(self) -> ObjectIdentifier {
        match self {
            Self::Sha256 => oid::SHA256,
            Self::Sha384 => oid::SHA384,
            Self::Sha512 => oid::SHA512,
        }
    }

    pub fn from_oid(identifier: &ObjectIdentifier) -> Result<Self> {
        match *identifier {
            oid::SHA256 => Ok(Self::Sha256),
            oid::SHA384 => Ok(Self::Sha384),
            oid::SHA512 => Ok(Self::Sha512),
            oid::SHA1 | oid::MD5 => {
                Err(Error::Policy(format!("the digest {identifier} is deprecated")))
            }
            _ => Err(Error::Policy(format!("the digest {identifier} is not supported"))),
        }
    }

    pub fn output_len(self) -> usize {
        match self {
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA-256",
            Self::Sha384 => "SHA-384",
            Self::Sha512 => "SHA-512",
        }
    }

    pub fn digest(self, data: &[u8]) -> Vec<u8> {
        let mut hasher = self.hasher();
        hasher.update(data);
        hasher.finish()
    }

    pub fn hasher(self) -> Hasher {
        match self {
            Self::Sha256 => Hasher::Sha256(Sha256::new()),
            Self::Sha384 => Hasher::Sha384(Sha384::new()),
            Self::Sha512 => Hasher::Sha512(Sha512::new()),
        }
    }

    /// The identifier with absent parameters, as RFC 5754 recommends for SHA-2.
    pub fn identifier(self) -> AlgorithmIdentifierOwned {
        AlgorithmIdentifierOwned { oid: self.oid(), parameters: None }
    }
}

/// An incremental digest, for hashing PDF byte ranges without copying them.
pub enum Hasher {
    Sha256(Sha256),
    Sha384(Sha384),
    Sha512(Sha512),
}

impl Hasher {
    pub fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha256(hasher) => hasher.update(data),
            Self::Sha384(hasher) => hasher.update(data),
            Self::Sha512(hasher) => hasher.update(data),
        }
    }

    pub fn finish(self) -> Vec<u8> {
        match self {
            Self::Sha256(hasher) => hasher.finalize().to_vec(),
            Self::Sha384(hasher) => hasher.finalize().to_vec(),
            Self::Sha512(hasher) => hasher.finalize().to_vec(),
        }
    }
}

/// How a key turns a digest into a signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub enum SignatureScheme {
    /// RSASSA-PKCS1-v1_5 (RFC 8017).
    #[serde(rename = "RSA-PKCS1-v1_5")]
    RsaPkcs1v15,
    /// RSASSA-PSS with MGF1 over the same digest and a salt as long as the digest.
    #[serde(rename = "RSA-PSS")]
    RsaPss,
    /// ECDSA over P-256, P-384 or P-521, with DER-encoded signatures.
    #[serde(rename = "ECDSA")]
    Ecdsa,
}

/// A signature scheme with its digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct SignatureAlgorithm {
    pub scheme: SignatureScheme,
    pub digest: DigestAlgorithm,
}

/// RSASSA-PSS-params (RFC 4055). Every field is written, since some validators do not apply the
/// SHA-1 defaults correctly.
#[derive(Clone, Debug, Eq, PartialEq, Sequence)]
struct PssParameters {
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT", optional = "true")]
    hash: Option<AlgorithmIdentifierOwned>,
    #[asn1(context_specific = "1", tag_mode = "EXPLICIT", optional = "true")]
    mask_generation: Option<AlgorithmIdentifierOwned>,
    #[asn1(context_specific = "2", tag_mode = "EXPLICIT", optional = "true")]
    salt_length: Option<u32>,
    #[asn1(context_specific = "3", tag_mode = "EXPLICIT", optional = "true")]
    trailer_field: Option<u32>,
}

impl SignatureAlgorithm {
    pub const fn new(scheme: SignatureScheme, digest: DigestAlgorithm) -> Self {
        Self { scheme, digest }
    }

    /// The `signatureAlgorithm` of a CMS SignerInfo or an X.509 signature.
    pub fn identifier(self) -> Result<AlgorithmIdentifierOwned> {
        let null = || Any::encode_from(&Null).map(Some);
        Ok(match (self.scheme, self.digest) {
            (SignatureScheme::RsaPkcs1v15, digest) => AlgorithmIdentifierOwned {
                oid: match digest {
                    DigestAlgorithm::Sha256 => oid::SHA256_WITH_RSA,
                    DigestAlgorithm::Sha384 => oid::SHA384_WITH_RSA,
                    DigestAlgorithm::Sha512 => oid::SHA512_WITH_RSA,
                },
                parameters: null()?,
            },
            (SignatureScheme::RsaPss, digest) => {
                let hash = AlgorithmIdentifierOwned { oid: digest.oid(), parameters: null()? };
                let parameters = PssParameters {
                    hash: Some(hash.clone()),
                    mask_generation: Some(AlgorithmIdentifierOwned {
                        oid: oid::MGF1,
                        parameters: Some(Any::encode_from(&hash)?),
                    }),
                    salt_length: Some(digest.output_len() as u32),
                    trailer_field: None,
                };
                AlgorithmIdentifierOwned {
                    oid: oid::RSASSA_PSS,
                    parameters: Some(Any::encode_from(&parameters)?),
                }
            }
            (SignatureScheme::Ecdsa, digest) => AlgorithmIdentifierOwned {
                oid: match digest {
                    DigestAlgorithm::Sha256 => oid::ECDSA_WITH_SHA256,
                    DigestAlgorithm::Sha384 => oid::ECDSA_WITH_SHA384,
                    DigestAlgorithm::Sha512 => oid::ECDSA_WITH_SHA512,
                },
                parameters: None,
            },
        })
    }

    /// Reads a signature algorithm identifier. CMS may name only the key type
    /// (`rsaEncryption`), so the digest named next to it is the fallback.
    pub fn from_identifier(
        identifier: &AlgorithmIdentifierOwned,
        digest_hint: Option<DigestAlgorithm>,
    ) -> Result<Self> {
        use DigestAlgorithm::{Sha256, Sha384, Sha512};
        use SignatureScheme::{Ecdsa, RsaPkcs1v15, RsaPss};

        let deprecated = || {
            Err(Error::Policy(format!("the signature algorithm {} is deprecated", identifier.oid)))
        };
        Ok(match identifier.oid {
            oid::SHA256_WITH_RSA => Self::new(RsaPkcs1v15, Sha256),
            oid::SHA384_WITH_RSA => Self::new(RsaPkcs1v15, Sha384),
            oid::SHA512_WITH_RSA => Self::new(RsaPkcs1v15, Sha512),
            oid::ECDSA_WITH_SHA256 => Self::new(Ecdsa, Sha256),
            oid::ECDSA_WITH_SHA384 => Self::new(Ecdsa, Sha384),
            oid::ECDSA_WITH_SHA512 => Self::new(Ecdsa, Sha512),
            oid::RSA_ENCRYPTION => Self::new(
                RsaPkcs1v15,
                digest_hint.ok_or_else(|| {
                    Error::Policy("rsaEncryption needs a digest algorithm next to it".into())
                })?,
            ),
            oid::EC_PUBLIC_KEY => Self::new(
                Ecdsa,
                digest_hint.ok_or_else(|| {
                    Error::Policy("ecPublicKey needs a digest algorithm next to it".into())
                })?,
            ),
            oid::RSASSA_PSS => {
                let parameters = identifier
                    .parameters
                    .as_ref()
                    .ok_or_else(|| Error::Policy("RSA-PSS needs explicit parameters".into()))?;
                let parameters = PssParameters::from_der(&parameters.to_der()?)?;
                let digest = DigestAlgorithm::from_oid(
                    &parameters
                        .hash
                        .as_ref()
                        .ok_or_else(|| Error::Policy("RSA-PSS with the SHA-1 default".into()))?
                        .oid,
                )?;
                let mask = parameters
                    .mask_generation
                    .as_ref()
                    .ok_or_else(|| Error::Policy("RSA-PSS with the MGF1-SHA-1 default".into()))?;
                let mask_digest = mask
                    .parameters
                    .as_ref()
                    .map(|any| AlgorithmIdentifierOwned::from_der(&any.to_der()?))
                    .transpose()?
                    .ok_or_else(|| Error::Policy("MGF1 without a digest".into()))?;
                if mask.oid != oid::MGF1 || DigestAlgorithm::from_oid(&mask_digest.oid)? != digest {
                    return Err(Error::Policy("RSA-PSS must use MGF1 with the same digest".into()));
                }
                if parameters.salt_length != Some(digest.output_len() as u32) {
                    return Err(Error::Policy("RSA-PSS salt must be as long as the digest".into()));
                }
                if parameters.trailer_field.is_some_and(|field| field != 1) {
                    return Err(Error::Policy("RSA-PSS trailer field must be 1".into()));
                }
                Self::new(RsaPss, digest)
            }
            oid::SHA1_WITH_RSA | oid::MD5_WITH_RSA | oid::ECDSA_WITH_SHA1 => return deprecated(),
            other => {
                return Err(Error::Policy(format!(
                    "the signature algorithm {other} is not supported"
                )));
            }
        })
    }

    pub fn name(self) -> String {
        let scheme = match self.scheme {
            SignatureScheme::RsaPkcs1v15 => "RSA-PKCS1-v1_5",
            SignatureScheme::RsaPss => "RSA-PSS",
            SignatureScheme::Ecdsa => "ECDSA",
        };
        format!("{scheme} with {}", self.digest.name())
    }
}

/// Elliptic curves the crate signs and verifies with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub enum Curve {
    #[serde(rename = "P-256")]
    P256,
    #[serde(rename = "P-384")]
    P384,
    #[serde(rename = "P-521")]
    P521,
}

/// What a public key is, as far as the policy is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "type")]
pub enum KeyKind {
    #[serde(rename = "RSA")]
    Rsa { bits: usize },
    #[serde(rename = "EC")]
    Ec { curve: Curve },
}

/// The algorithms a deployment accepts. The default follows ETSI TS 119 312 for new
/// signatures: SHA-2 digests, RSA keys of at least 2048 bits, NIST curves.
#[derive(Clone, Debug)]
pub struct AlgorithmPolicy {
    pub digests: Vec<DigestAlgorithm>,
    pub schemes: Vec<SignatureScheme>,
    pub curves: Vec<Curve>,
    pub minimum_rsa_bits: usize,
    pub maximum_rsa_bits: usize,
}

impl Default for AlgorithmPolicy {
    fn default() -> Self {
        Self {
            digests: vec![
                DigestAlgorithm::Sha256,
                DigestAlgorithm::Sha384,
                DigestAlgorithm::Sha512,
            ],
            schemes: vec![
                SignatureScheme::RsaPkcs1v15,
                SignatureScheme::RsaPss,
                SignatureScheme::Ecdsa,
            ],
            curves: vec![Curve::P256, Curve::P384, Curve::P521],
            minimum_rsa_bits: 2048,
            maximum_rsa_bits: 8192,
        }
    }
}

impl AlgorithmPolicy {
    pub fn check_digest(&self, digest: DigestAlgorithm) -> Result<()> {
        if self.digests.contains(&digest) {
            Ok(())
        } else {
            Err(Error::Policy(format!("{} is not allowed", digest.name())))
        }
    }

    pub fn check_key(&self, key: KeyKind) -> Result<()> {
        match key {
            KeyKind::Rsa { bits } if bits < self.minimum_rsa_bits => Err(Error::Policy(format!(
                "a {bits}-bit RSA key is below the {}-bit minimum",
                self.minimum_rsa_bits
            ))),
            KeyKind::Rsa { bits } if bits > self.maximum_rsa_bits => {
                Err(Error::Policy(format!("a {bits}-bit RSA key is above the allowed maximum")))
            }
            KeyKind::Ec { curve } if !self.curves.contains(&curve) => {
                Err(Error::Policy(format!("the curve {curve:?} is not allowed")))
            }
            _ => Ok(()),
        }
    }

    /// Checks that `algorithm` is allowed and fits `key`.
    pub fn check(&self, algorithm: SignatureAlgorithm, key: KeyKind) -> Result<()> {
        self.check_digest(algorithm.digest)?;
        self.check_key(key)?;
        if !self.schemes.contains(&algorithm.scheme) {
            return Err(Error::Policy(format!("{} is not allowed", algorithm.name())));
        }
        match (algorithm.scheme, key) {
            (SignatureScheme::RsaPkcs1v15 | SignatureScheme::RsaPss, KeyKind::Rsa { .. })
            | (SignatureScheme::Ecdsa, KeyKind::Ec { .. }) => Ok(()),
            _ => Err(Error::Policy(format!("{} does not fit a {key:?} key", algorithm.name()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_match_the_fips_180_4_vectors() {
        // FIPS 180-4 examples: "abc".
        let hex = |bytes: Vec<u8>| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(DigestAlgorithm::Sha256.digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(DigestAlgorithm::Sha384.digest(b"abc")),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed\
             8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(
            hex(DigestAlgorithm::Sha512.digest(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
    }

    #[test]
    fn identifiers_round_trip_and_deprecated_ones_are_refused() {
        for scheme in
            [SignatureScheme::RsaPkcs1v15, SignatureScheme::RsaPss, SignatureScheme::Ecdsa]
        {
            for digest in
                [DigestAlgorithm::Sha256, DigestAlgorithm::Sha384, DigestAlgorithm::Sha512]
            {
                let algorithm = SignatureAlgorithm::new(scheme, digest);
                let identifier = algorithm.identifier().unwrap();
                let encoded = identifier.to_der().unwrap();
                let decoded = AlgorithmIdentifierOwned::from_der(&encoded).unwrap();
                assert_eq!(SignatureAlgorithm::from_identifier(&decoded, None).unwrap(), algorithm);
            }
        }
        for deprecated in [oid::SHA1_WITH_RSA, oid::MD5_WITH_RSA, oid::ECDSA_WITH_SHA1] {
            let identifier = AlgorithmIdentifierOwned { oid: deprecated, parameters: None };
            assert!(matches!(
                SignatureAlgorithm::from_identifier(&identifier, None),
                Err(Error::Policy(_))
            ));
        }
        assert!(DigestAlgorithm::from_oid(&oid::SHA1).is_err());
        assert!(DigestAlgorithm::from_oid(&oid::MD5).is_err());
    }

    #[test]
    fn the_default_policy_refuses_small_rsa_keys_and_mismatched_schemes() {
        let policy = AlgorithmPolicy::default();
        let pss = SignatureAlgorithm::new(SignatureScheme::RsaPss, DigestAlgorithm::Sha256);
        assert!(policy.check(pss, KeyKind::Rsa { bits: 2048 }).is_ok());
        assert!(policy.check(pss, KeyKind::Rsa { bits: 1024 }).is_err());
        assert!(policy.check(pss, KeyKind::Ec { curve: Curve::P256 }).is_err());
        let strict =
            AlgorithmPolicy { digests: vec![DigestAlgorithm::Sha384], ..Default::default() };
        assert!(strict.check(pss, KeyKind::Rsa { bits: 3072 }).is_err());
    }
}
