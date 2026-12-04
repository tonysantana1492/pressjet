//! Signing providers: where the private key lives and how a digest becomes a signature.
//!
//! The rest of the crate sees only [`SigningProvider`]. A provider never hands out key material:
//! it signs a digest and names its certificate. Every signature a provider returns is verified
//! against that certificate before it is embedded, so a misconfigured HSM or KMS key, or a fault
//! during signing, is refused instead of producing a PDF that no reader accepts.

use std::fmt;

use der::{Decode, Encode};
use p12_keystore::{KeyStore, KeyStoreEntry, Pkcs12ImportPolicy};
use rsa::pkcs8::{DecodePrivateKey, PrivateKeyInfoRef};
use rsa::{Pkcs1v15Sign, Pss};
use sha2::{Sha256, Sha384, Sha512};
use signature::hazmat::PrehashSigner;
use x509_cert::Certificate;
use zeroize::Zeroizing;

use crate::algorithm::{
    AlgorithmPolicy, Curve, DigestAlgorithm, SignatureAlgorithm, SignatureScheme, oid,
};
use crate::error::{Error, Result};
use crate::key::PublicKey;

#[cfg(feature = "pkcs11")]
pub mod pkcs11;
pub mod remote;

/// Something that can sign a digest with the key of one certificate.
///
/// `sign_digest` receives the digest of the CMS signed attributes, computed with
/// `algorithm().digest`, and returns the signature as CMS carries it (ECDSA in DER).
pub trait SigningProvider: Send + Sync {
    /// The signer's certificate.
    fn certificate(&self) -> &Certificate;
    /// Intermediate certificates to embed, from the signer's issuer upwards. Trust anchors may be
    /// left out.
    fn chain(&self) -> &[Certificate] {
        &[]
    }
    fn algorithm(&self) -> SignatureAlgorithm;
    fn sign_digest(&self, digest: &[u8]) -> Result<Vec<u8>>;
}

/// Signs `digest` with `provider` and checks the result against its certificate.
pub(crate) fn sign_checked(
    provider: &dyn SigningProvider,
    digest: &[u8],
    policy: &AlgorithmPolicy,
) -> Result<Vec<u8>> {
    let algorithm = provider.algorithm();
    let key =
        PublicKey::from_spki(provider.certificate().tbs_certificate().subject_public_key_info())?;
    policy.check(algorithm, key.kind())?;
    let signature = provider.sign_digest(digest)?;
    key.verify_digest(algorithm, digest, &signature, policy).map_err(|_| {
        Error::Provider("the provider's signature does not match its certificate".into())
    })?;
    Ok(signature)
}

enum Secret {
    Rsa(rsa::PrivateKey),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
    P521(p521::ecdsa::SigningKey),
}

/// A private key held in this process. The key types wipe themselves when dropped, and the
/// encoded key is kept only in wiping buffers while it is parsed.
pub struct SoftwareKey {
    secret: Secret,
    certificate: Certificate,
    chain: Vec<Certificate>,
    algorithm: SignatureAlgorithm,
}

impl fmt::Debug for SoftwareKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SoftwareKey")
            .field("subject", &self.certificate.tbs_certificate().subject().to_string())
            .field("algorithm", &self.algorithm.name())
            .finish_non_exhaustive()
    }
}

impl SoftwareKey {
    /// A key given as PKCS#8 DER with its certificate and chain. The algorithm defaults to
    /// RSA PKCS#1 v1.5 with SHA-256 for RSA keys and ECDSA with the curve's matching digest.
    pub fn from_pkcs8(
        pkcs8: &[u8],
        certificate: Certificate,
        chain: Vec<Certificate>,
    ) -> Result<Self> {
        fn unreadable<E>(_: E) -> Error {
            Error::Provider("the private key could not be read".into())
        }
        let info = PrivateKeyInfoRef::from_der(pkcs8).map_err(unreadable)?;
        let (secret, algorithm) = match info.algorithm.oid {
            oid::RSA_ENCRYPTION => (
                Secret::Rsa(rsa::PrivateKey::from_pkcs8_der(pkcs8).map_err(unreadable)?),
                SignatureAlgorithm::new(SignatureScheme::RsaPkcs1v15, DigestAlgorithm::Sha256),
            ),
            oid::EC_PUBLIC_KEY => {
                let curve = info.algorithm.parameters.and_then(|parameters| {
                    parameters.decode_as::<const_oid::ObjectIdentifier>().ok()
                });
                match curve {
                    Some(oid::SECP256R1) => (
                        Secret::P256(
                            p256::ecdsa::SigningKey::from_pkcs8_der(pkcs8).map_err(unreadable)?,
                        ),
                        SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha256),
                    ),
                    Some(oid::SECP384R1) => (
                        Secret::P384(
                            p384::ecdsa::SigningKey::from_pkcs8_der(pkcs8).map_err(unreadable)?,
                        ),
                        SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha384),
                    ),
                    Some(oid::SECP521R1) => (
                        Secret::P521(
                            p521::ecdsa::SigningKey::from_pkcs8_der(pkcs8).map_err(unreadable)?,
                        ),
                        SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha512),
                    ),
                    _ => return Err(Error::Policy("the key's curve is not supported".into())),
                }
            }
            other => return Err(Error::Policy(format!("the key type {other} is not supported"))),
        };
        let key = Self { secret, certificate, chain, algorithm };
        key.check_pair()?;
        Ok(key)
    }

    /// Reads a PKCS#12 archive: the first private key, the certificate that matches it, and every
    /// other certificate as the chain.
    pub fn from_pkcs12(archive: &[u8], passphrase: &str) -> Result<Self> {
        let store = KeyStore::from_pkcs12(archive, passphrase, Pkcs12ImportPolicy::Relaxed)
            .map_err(|_| Error::Provider("the PKCS#12 archive could not be opened".into()))?;
        let mut key: Option<Zeroizing<Vec<u8>>> = None;
        let mut certificates: Vec<Vec<u8>> = Vec::new();
        let mut add = |der: &[u8]| {
            if !certificates.iter().any(|known| known == der) {
                certificates.push(der.to_vec());
            }
        };
        for (_, entry) in store.entries() {
            match entry {
                KeyStoreEntry::PrivateKeyChain(chain) => {
                    if key.is_none() {
                        key = Some(Zeroizing::new(chain.key().as_der().to_vec()));
                    }
                    for certificate in chain.certs() {
                        add(certificate.as_der());
                    }
                }
                KeyStoreEntry::Certificate(certificate) => add(certificate.as_der()),
                KeyStoreEntry::Secret(_) => {}
            }
        }
        drop(store);
        let key = key.ok_or_else(|| Error::Provider("the archive holds no private key".into()))?;
        let certificates = certificates
            .iter()
            .map(|der| Certificate::from_der(der))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut first = None;
        for (index, certificate) in certificates.iter().enumerate() {
            let candidate = Self::from_pkcs8(&key, certificate.clone(), Vec::new());
            if candidate.is_ok() {
                first = Some(index);
                break;
            }
        }
        let index = first.ok_or_else(|| {
            Error::Provider("no certificate in the archive matches its key".into())
        })?;
        let mut chain = certificates;
        let certificate = chain.remove(index);
        Self::from_pkcs8(&key, certificate, chain)
    }

    /// Chooses the signature algorithm; it must fit the key.
    pub fn with_algorithm(mut self, algorithm: SignatureAlgorithm) -> Result<Self> {
        let fits = matches!(
            (&self.secret, algorithm.scheme),
            (Secret::Rsa(_), SignatureScheme::RsaPkcs1v15 | SignatureScheme::RsaPss)
                | (Secret::P256(_) | Secret::P384(_) | Secret::P521(_), SignatureScheme::Ecdsa)
        );
        if !fits {
            return Err(Error::Policy(format!("{} does not fit this key", algorithm.name())));
        }
        self.algorithm = algorithm;
        Ok(self)
    }

    pub fn curve(&self) -> Option<Curve> {
        match self.secret {
            Secret::Rsa(_) => None,
            Secret::P256(_) => Some(Curve::P256),
            Secret::P384(_) => Some(Curve::P384),
            Secret::P521(_) => Some(Curve::P521),
        }
    }

    /// The key must sign what the certificate verifies.
    fn check_pair(&self) -> Result<()> {
        let digest = self.algorithm.digest.digest(b"pressjet key pair check");
        let signature = self.sign_digest(&digest)?;
        PublicKey::from_spki(self.certificate.tbs_certificate().subject_public_key_info())?
            .verify_digest(self.algorithm, &digest, &signature, &permissive())
            .map_err(|_| Error::Provider("the certificate does not match the private key".into()))
    }
}

/// A policy that accepts every supported algorithm and key size, used only to check that a key
/// matches its certificate; the signing policy is applied separately.
fn permissive() -> AlgorithmPolicy {
    AlgorithmPolicy { minimum_rsa_bits: 1024, ..AlgorithmPolicy::default() }
}

impl SigningProvider for SoftwareKey {
    fn certificate(&self) -> &Certificate {
        &self.certificate
    }

    fn chain(&self) -> &[Certificate] {
        &self.chain
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        self.algorithm
    }

    fn sign_digest(&self, digest: &[u8]) -> Result<Vec<u8>> {
        fn failed<E>(_: E) -> Error {
            Error::Provider("the key could not sign".into())
        }
        let digest_algorithm = self.algorithm.digest;
        if digest.len() != digest_algorithm.output_len() {
            return Err(Error::Provider("the digest has the wrong length".into()));
        }
        // RSA signing is blinded with the system random number generator.
        let mut rng = getrandom::SysRng;
        match (&self.secret, self.algorithm.scheme) {
            (Secret::Rsa(key), SignatureScheme::RsaPkcs1v15) => {
                let padding = match digest_algorithm {
                    DigestAlgorithm::Sha256 => Pkcs1v15Sign::new::<Sha256>(),
                    DigestAlgorithm::Sha384 => Pkcs1v15Sign::new::<Sha384>(),
                    DigestAlgorithm::Sha512 => Pkcs1v15Sign::new::<Sha512>(),
                };
                key.sign_with_rng(&mut rng, padding, digest).map_err(failed)
            }
            (Secret::Rsa(key), SignatureScheme::RsaPss) => match digest_algorithm {
                DigestAlgorithm::Sha256 => {
                    key.sign_with_rng(&mut rng, Pss::<Sha256>::new(), digest)
                }
                DigestAlgorithm::Sha384 => {
                    key.sign_with_rng(&mut rng, Pss::<Sha384>::new(), digest)
                }
                DigestAlgorithm::Sha512 => {
                    key.sign_with_rng(&mut rng, Pss::<Sha512>::new(), digest)
                }
            }
            .map_err(failed),
            (Secret::P256(key), SignatureScheme::Ecdsa) => {
                let signature: p256::ecdsa::DerSignature =
                    key.sign_prehash(digest).map_err(failed)?;
                Ok(signature.as_bytes().to_vec())
            }
            (Secret::P384(key), SignatureScheme::Ecdsa) => {
                let signature: p384::ecdsa::DerSignature =
                    key.sign_prehash(digest).map_err(failed)?;
                Ok(signature.as_bytes().to_vec())
            }
            (Secret::P521(key), SignatureScheme::Ecdsa) => {
                let signature: p521::ecdsa::DerSignature =
                    key.sign_prehash(digest).map_err(failed)?;
                Ok(signature.as_bytes().to_vec())
            }
            _ => Err(Error::Policy("the algorithm does not fit the key".into())),
        }
    }
}

/// A provider for keys that sign elsewhere, in a browser, a phone or a separate service, called
/// synchronously through a closure. For a signer that answers later, use
/// [`crate::PreparedSignature`] directly.
pub struct CallbackProvider<F> {
    certificate: Certificate,
    chain: Vec<Certificate>,
    algorithm: SignatureAlgorithm,
    sign: F,
}

impl<F> CallbackProvider<F>
where
    F: Fn(&[u8]) -> Result<Vec<u8>> + Send + Sync,
{
    pub fn new(
        certificate: Certificate,
        chain: Vec<Certificate>,
        algorithm: SignatureAlgorithm,
        sign: F,
    ) -> Self {
        Self { certificate, chain, algorithm, sign }
    }
}

impl<F> SigningProvider for CallbackProvider<F>
where
    F: Fn(&[u8]) -> Result<Vec<u8>> + Send + Sync,
{
    fn certificate(&self) -> &Certificate {
        &self.certificate
    }

    fn chain(&self) -> &[Certificate] {
        &self.chain
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        self.algorithm
    }

    fn sign_digest(&self, digest: &[u8]) -> Result<Vec<u8>> {
        (self.sign)(digest)
    }
}

/// Encodes a certificate list for embedding; used by providers that read PEM or DER bundles.
pub fn read_certificates(bytes: &[u8]) -> Result<Vec<Certificate>> {
    let text = std::str::from_utf8(bytes).ok().filter(|text| text.contains("-----BEGIN"));
    match text {
        Some(text) => {
            let mut found = Vec::new();
            let mut rest = text;
            while let Some(start) = rest.find("-----BEGIN CERTIFICATE-----") {
                let after = &rest[start + 27..];
                let end = after
                    .find("-----END CERTIFICATE-----")
                    .ok_or_else(|| Error::Certificate("an unterminated PEM block".into()))?;
                let body: String = after[..end].chars().filter(|c| !c.is_whitespace()).collect();
                let der = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, body)
                    .map_err(|_| Error::Certificate("a PEM block is not base64".into()))?;
                found.push(Certificate::from_der(&der)?);
                rest = &after[end + 25..];
            }
            Ok(found)
        }
        None => Ok(vec![Certificate::from_der(bytes)?]),
    }
}

/// The DER bytes of a certificate.
pub fn certificate_der(certificate: &Certificate) -> Result<Vec<u8>> {
    Ok(certificate.to_der()?)
}
