//! Keys in a PKCS#11 token or HSM (feature `pkcs11`), through the `cryptoki` bindings.
//!
//! The private key is found by label and never leaves the token. The token signs the digest:
//! `CKM_RSA_PKCS` over a DigestInfo, `CKM_RSA_PKCS_PSS` with MGF1 over the same digest, or
//! `CKM_ECDSA`, whose `r || s` output is re-encoded as DER.

use std::fmt;
use std::sync::Mutex;

use cryptoki::context::{CInitializeArgs, Pkcs11};
use cryptoki::mechanism::rsa::{PkcsMgfType, PkcsPssParams};
use cryptoki::mechanism::{Mechanism, MechanismType};
use cryptoki::object::{Attribute, AttributeType, ObjectClass, ObjectHandle};
use cryptoki::session::{Session, UserType};
use cryptoki::types::AuthPin;
use der::Decode;
use x509_cert::Certificate;

use super::SigningProvider;
use crate::algorithm::{Curve, DigestAlgorithm, SignatureAlgorithm, SignatureScheme};
use crate::error::{Error, Result};
use crate::key::{PublicKey, ecdsa_raw_to_der};

/// The DER prefix of a DigestInfo for each digest (RFC 8017, 9.2, note 1).
fn digest_info_prefix(digest: DigestAlgorithm) -> &'static [u8] {
    match digest {
        DigestAlgorithm::Sha256 => &[
            0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x01, 0x05, 0x00, 0x04, 0x20,
        ],
        DigestAlgorithm::Sha384 => &[
            0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x02, 0x05, 0x00, 0x04, 0x30,
        ],
        DigestAlgorithm::Sha512 => &[
            0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x03, 0x05, 0x00, 0x04, 0x40,
        ],
    }
}

fn failed<E: fmt::Display>(what: &'static str) -> impl Fn(E) -> Error {
    move |error| Error::Provider(format!("PKCS#11 {what}: {error}"))
}

/// A private key in a PKCS#11 token, with its certificate.
pub struct Pkcs11Key {
    // Kept alive for the session's lifetime.
    _context: Pkcs11,
    session: Mutex<Session>,
    key: ObjectHandle,
    certificate: Certificate,
    chain: Vec<Certificate>,
    algorithm: SignatureAlgorithm,
    curve: Option<Curve>,
}

impl fmt::Debug for Pkcs11Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Pkcs11Key")
            .field("subject", &self.certificate.tbs_certificate().subject().to_string())
            .field("algorithm", &self.algorithm.name())
            .finish_non_exhaustive()
    }
}

impl Pkcs11Key {
    /// Opens `module` (a PKCS#11 library path), logs into the first token whose label is
    /// `token_label`, and finds the private key and the certificate labelled `key_label`. The
    /// certificate may instead be given in `certificate`, for tokens that do not store it.
    pub fn open(
        module: &str,
        token_label: &str,
        pin: &str,
        key_label: &str,
        certificate: Option<Certificate>,
        chain: Vec<Certificate>,
    ) -> Result<Self> {
        let context = Pkcs11::new(module).map_err(failed("module"))?;
        // Another part of the process may have initialized the module already; that is fine.
        match context
            .initialize(CInitializeArgs::new(cryptoki::context::CInitializeFlags::OS_LOCKING_OK))
        {
            Ok(())
            | Err(cryptoki::error::Error::Pkcs11(
                cryptoki::error::RvError::CryptokiAlreadyInitialized,
                _,
            )) => {}
            Err(error) => return Err(failed("initialization")(error)),
        }
        let slot = context
            .get_slots_with_token()
            .map_err(failed("slots"))?
            .into_iter()
            .find(|slot| {
                context
                    .get_token_info(*slot)
                    .is_ok_and(|info| info.label().trim_end() == token_label)
            })
            .ok_or_else(|| Error::Provider(format!("no PKCS#11 token labelled {token_label}")))?;
        let session = context.open_ro_session(slot).map_err(failed("session"))?;
        session.login(UserType::User, Some(&AuthPin::new(pin.into()))).map_err(failed("login"))?;
        let find = |class: ObjectClass| {
            session
                .find_objects(&[
                    Attribute::Class(class),
                    Attribute::Label(key_label.as_bytes().to_vec()),
                ])
                .map_err(failed("search"))
        };
        let key = *find(ObjectClass::PRIVATE_KEY)?
            .first()
            .ok_or_else(|| Error::Provider(format!("no private key labelled {key_label}")))?;
        let certificate = match certificate {
            Some(certificate) => certificate,
            None => {
                let handle = *find(ObjectClass::CERTIFICATE)?.first().ok_or_else(|| {
                    Error::Provider(format!("no certificate labelled {key_label}"))
                })?;
                let value = session
                    .get_attributes(handle, &[AttributeType::Value])
                    .map_err(failed("certificate"))?
                    .into_iter()
                    .find_map(|attribute| match attribute {
                        Attribute::Value(der) => Some(der),
                        _ => None,
                    })
                    .ok_or_else(|| {
                        Error::Provider("the token's certificate has no value".into())
                    })?;
                Certificate::from_der(&value)?
            }
        };
        let (algorithm, curve) =
            match PublicKey::from_spki(certificate.tbs_certificate().subject_public_key_info())? {
                PublicKey::Rsa(_) => (
                    SignatureAlgorithm::new(SignatureScheme::RsaPkcs1v15, DigestAlgorithm::Sha256),
                    None,
                ),
                PublicKey::P256(_) => (
                    SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha256),
                    Some(Curve::P256),
                ),
                PublicKey::P384(_) => (
                    SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha384),
                    Some(Curve::P384),
                ),
                PublicKey::P521(_) => (
                    SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha512),
                    Some(Curve::P521),
                ),
            };
        Ok(Self {
            _context: context,
            session: Mutex::new(session),
            key,
            certificate,
            chain,
            algorithm,
            curve,
        })
    }

    /// Chooses the signature algorithm; it must fit the key.
    pub fn with_algorithm(mut self, algorithm: SignatureAlgorithm) -> Result<Self> {
        let fits = matches!(
            (self.curve, algorithm.scheme),
            (None, SignatureScheme::RsaPkcs1v15 | SignatureScheme::RsaPss)
                | (Some(_), SignatureScheme::Ecdsa)
        );
        if !fits {
            return Err(Error::Policy(format!("{} does not fit this key", algorithm.name())));
        }
        self.algorithm = algorithm;
        Ok(self)
    }
}

impl SigningProvider for Pkcs11Key {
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
        let (hash, mgf, salt) = match self.algorithm.digest {
            DigestAlgorithm::Sha256 => (MechanismType::SHA256, PkcsMgfType::MGF1_SHA256, 32u64),
            DigestAlgorithm::Sha384 => (MechanismType::SHA384, PkcsMgfType::MGF1_SHA384, 48),
            DigestAlgorithm::Sha512 => (MechanismType::SHA512, PkcsMgfType::MGF1_SHA512, 64),
        };
        let session = self
            .session
            .lock()
            .map_err(|_| Error::Provider("the PKCS#11 session is poisoned".into()))?;
        match self.algorithm.scheme {
            SignatureScheme::RsaPkcs1v15 => {
                let info = [digest_info_prefix(self.algorithm.digest), digest].concat();
                session.sign(&Mechanism::RsaPkcs, self.key, &info).map_err(failed("signing"))
            }
            SignatureScheme::RsaPss => {
                let parameters = PkcsPssParams { hash_alg: hash, mgf, s_len: salt.into() };
                session
                    .sign(&Mechanism::RsaPkcsPss(parameters), self.key, digest)
                    .map_err(failed("signing"))
            }
            SignatureScheme::Ecdsa => {
                let raw =
                    session.sign(&Mechanism::Ecdsa, self.key, digest).map_err(failed("signing"))?;
                ecdsa_raw_to_der(
                    self.curve
                        .ok_or_else(|| Error::Provider("an EC key without a curve".into()))?,
                    &raw,
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_info_prefixes_are_the_rfc_8017_encodings() {
        for (digest, length) in [
            (DigestAlgorithm::Sha256, 32u8),
            (DigestAlgorithm::Sha384, 48),
            (DigestAlgorithm::Sha512, 64),
        ] {
            let prefix = digest_info_prefix(digest);
            assert_eq!(prefix[1] as usize, prefix.len() - 2 + length as usize);
            assert_eq!(*prefix.last().unwrap(), length);
            assert_eq!(
                &prefix[6..15],
                &digest
                    .identifier()
                    .oid
                    .as_bytes()
                    .iter()
                    .copied()
                    .chain([0x05, 0x00])
                    .collect::<Vec<_>>()[..9]
            );
        }
    }
}
