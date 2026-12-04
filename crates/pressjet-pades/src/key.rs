//! Public keys read from certificates, and signature verification over a precomputed digest.

use der::{Decode, Encode};
use rsa::pkcs8::DecodePublicKey;
use rsa::traits::PublicKeyParts;
use rsa::{Pkcs1v15Sign, Pss};
use sha2::{Sha256, Sha384, Sha512};
use signature::hazmat::PrehashVerifier;
use spki::{SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef};

use crate::algorithm::{
    AlgorithmPolicy, Curve, DigestAlgorithm, KeyKind, SignatureAlgorithm, SignatureScheme, oid,
};
use crate::error::{Error, Result};

/// A verifying key of a kind the crate supports.
#[derive(Clone, Debug)]
pub enum PublicKey {
    Rsa(rsa::PublicKey),
    P256(p256::ecdsa::VerifyingKey),
    P384(p384::ecdsa::VerifyingKey),
    P521(p521::ecdsa::VerifyingKey),
}

impl PublicKey {
    pub fn from_spki(spki: &SubjectPublicKeyInfoOwned) -> Result<Self> {
        let der = spki.to_der()?;
        fn unreadable<E>(_: E) -> Error {
            Error::Certificate("the public key could not be read".into())
        }
        match spki.algorithm.oid {
            oid::RSA_ENCRYPTION => {
                // `try_from` applies the crate's own 1024-8192 bit bounds; the policy applies ours.
                let reference = SubjectPublicKeyInfoRef::from_der(&der)?;
                Ok(Self::Rsa(rsa::PublicKey::try_from(reference).map_err(unreadable)?))
            }
            oid::EC_PUBLIC_KEY => match curve_of(spki)? {
                Curve::P256 => Ok(Self::P256(
                    p256::ecdsa::VerifyingKey::from_public_key_der(&der).map_err(unreadable)?,
                )),
                Curve::P384 => Ok(Self::P384(
                    p384::ecdsa::VerifyingKey::from_public_key_der(&der).map_err(unreadable)?,
                )),
                Curve::P521 => Ok(Self::P521(
                    p521::ecdsa::VerifyingKey::from_public_key_der(&der).map_err(unreadable)?,
                )),
            },
            other => Err(Error::Policy(format!("the key type {other} is not supported"))),
        }
    }

    pub fn kind(&self) -> KeyKind {
        match self {
            Self::Rsa(key) => KeyKind::Rsa { bits: key.size() * 8 },
            Self::P256(_) => KeyKind::Ec { curve: Curve::P256 },
            Self::P384(_) => KeyKind::Ec { curve: Curve::P384 },
            Self::P521(_) => KeyKind::Ec { curve: Curve::P521 },
        }
    }

    /// Verifies `signature` over `digest`, which `algorithm.digest` produced.
    pub fn verify_digest(
        &self,
        algorithm: SignatureAlgorithm,
        digest: &[u8],
        signature: &[u8],
        policy: &AlgorithmPolicy,
    ) -> Result<()> {
        policy.check(algorithm, self.kind())?;
        if digest.len() != algorithm.digest.output_len() {
            return Err(Error::Encoding("the digest has the wrong length".into()));
        }
        fn invalid<E>(_: E) -> Error {
            Error::Provider("the signature does not verify".into())
        }
        match (self, algorithm.scheme) {
            (Self::Rsa(key), SignatureScheme::RsaPkcs1v15) => {
                let padding = match algorithm.digest {
                    DigestAlgorithm::Sha256 => Pkcs1v15Sign::new::<Sha256>(),
                    DigestAlgorithm::Sha384 => Pkcs1v15Sign::new::<Sha384>(),
                    DigestAlgorithm::Sha512 => Pkcs1v15Sign::new::<Sha512>(),
                };
                key.verify(padding, digest, signature).map_err(invalid)
            }
            (Self::Rsa(key), SignatureScheme::RsaPss) => match algorithm.digest {
                DigestAlgorithm::Sha256 => key.verify(Pss::<Sha256>::new(), digest, signature),
                DigestAlgorithm::Sha384 => key.verify(Pss::<Sha384>::new(), digest, signature),
                DigestAlgorithm::Sha512 => key.verify(Pss::<Sha512>::new(), digest, signature),
            }
            .map_err(invalid),
            (Self::P256(key), SignatureScheme::Ecdsa) => {
                let signature = p256::ecdsa::DerSignature::try_from(signature).map_err(invalid)?;
                key.verify_prehash(digest, &signature).map_err(invalid)
            }
            (Self::P384(key), SignatureScheme::Ecdsa) => {
                let signature = p384::ecdsa::DerSignature::try_from(signature).map_err(invalid)?;
                key.verify_prehash(digest, &signature).map_err(invalid)
            }
            (Self::P521(key), SignatureScheme::Ecdsa) => {
                let signature = p521::ecdsa::DerSignature::try_from(signature).map_err(invalid)?;
                key.verify_prehash(digest, &signature).map_err(invalid)
            }
            _ => Err(Error::Policy(format!("{} does not fit this key", algorithm.name()))),
        }
    }

    /// Hashes `message` and verifies `signature` over it.
    pub fn verify_message(
        &self,
        algorithm: SignatureAlgorithm,
        message: &[u8],
        signature: &[u8],
        policy: &AlgorithmPolicy,
    ) -> Result<()> {
        self.verify_digest(algorithm, &algorithm.digest.digest(message), signature, policy)
    }
}

pub(crate) fn curve_of(spki: &SubjectPublicKeyInfoOwned) -> Result<Curve> {
    let curve = spki
        .algorithm
        .parameters
        .as_ref()
        .and_then(|parameters| parameters.decode_as::<const_oid::ObjectIdentifier>().ok())
        .ok_or_else(|| Error::Certificate("an EC key without a named curve".into()))?;
    match curve {
        oid::SECP256R1 => Ok(Curve::P256),
        oid::SECP384R1 => Ok(Curve::P384),
        oid::SECP521R1 => Ok(Curve::P521),
        other => Err(Error::Policy(format!("the curve {other} is not supported"))),
    }
}

/// Converts a fixed-width `r || s` ECDSA signature, as PKCS#11 and Azure Key Vault return it,
/// into the DER form CMS carries.
pub fn ecdsa_raw_to_der(curve: Curve, raw: &[u8]) -> Result<Vec<u8>> {
    fn invalid<E>(_: E) -> Error {
        Error::Provider("the ECDSA signature has the wrong size".into())
    }
    Ok(match curve {
        Curve::P256 => {
            p256::ecdsa::Signature::from_slice(raw).map_err(invalid)?.to_der().as_bytes().to_vec()
        }
        Curve::P384 => {
            p384::ecdsa::Signature::from_slice(raw).map_err(invalid)?.to_der().as_bytes().to_vec()
        }
        Curve::P521 => {
            p521::ecdsa::Signature::from_slice(raw).map_err(invalid)?.to_der().as_bytes().to_vec()
        }
    })
}
