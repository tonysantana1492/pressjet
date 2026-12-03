//! A throwaway PKI for tests, examples and benchmarks: a root, an issuing CA, signer
//! certificates, a time-stamp authority, an OCSP responder and CRLs, all in memory.
//!
//! Never use it to sign anything real: every key is generated per process and the names are
//! under the reserved `.test` domain.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use der::asn1::{BitString, GeneralizedTime, Ia5String, OctetString, UtcTime};
use der::{Any, Decode, Encode, Sequence};
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
use sha1::{Digest as _, Sha1};
use signature::hazmat::PrehashSigner;
use spki::{AlgorithmIdentifierOwned, SubjectPublicKeyInfoOwned};
use x509_cert::Certificate;
use x509_cert::crl::{CertificateList, RevokedCert, TbsCertList};
use x509_cert::ext::Extension;
use x509_cert::ext::pkix::name::{DistributionPointName, GeneralName};
use x509_cert::ext::pkix::{
    AccessDescription, AuthorityInfoAccessSyntax, AuthorityKeyIdentifier, BasicConstraints,
    CrlDistributionPoints, ExtendedKeyUsage, KeyUsage, KeyUsages, SubjectKeyIdentifier,
    crl::dp::DistributionPoint,
};
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::time::Time;
use x509_ocsp::{
    BasicOcspResponse, CertStatus, OcspGeneralizedTime, OcspResponse, ResponderId, ResponseData,
    SingleResponse, Version,
};
use x509_tsp::{GeneralizedTimeNanos, TimeStampReq, TimeStampResp, TspVersion, TstInfo};

use crate::algorithm::{DigestAlgorithm, SignatureAlgorithm, SignatureScheme, oid};
use crate::cms::PendingCms;
use crate::error::{Error, Result};
use crate::provider::SoftwareKey;
use crate::revocation::RevocationSource;
use crate::tsp::TimestampAuthority;

pub const DAY: Duration = Duration::from_secs(86_400);

/// Key types the kit generates.
#[derive(Clone, Copy, Debug)]
pub enum KeySpec {
    Rsa(usize),
    P256,
    P384,
    P521,
}

enum Secret {
    Rsa(Box<rsa::PrivateKey>),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
    P521(p521::ecdsa::SigningKey),
}

fn random_scalar<T>(size: usize, make: impl Fn(&[u8]) -> Option<T>) -> T {
    loop {
        let mut bytes = vec![0u8; size];
        getrandom::fill(&mut bytes).expect("randomness");
        if size == 66 {
            bytes[0] &= 0x01;
        }
        if let Some(key) = make(&bytes) {
            return key;
        }
    }
}

/// A generated key pair.
pub struct TestKey {
    secret: Secret,
}

impl TestKey {
    pub fn generate(spec: KeySpec) -> Self {
        let secret = match spec {
            KeySpec::Rsa(bits) => Secret::Rsa(Box::new(
                rsa::PrivateKey::new(&mut getrandom::SysRng, bits).expect("an RSA key"),
            )),
            KeySpec::P256 => {
                Secret::P256(random_scalar(32, |b| p256::ecdsa::SigningKey::from_slice(b).ok()))
            }
            KeySpec::P384 => {
                Secret::P384(random_scalar(48, |b| p384::ecdsa::SigningKey::from_slice(b).ok()))
            }
            KeySpec::P521 => {
                Secret::P521(random_scalar(66, |b| p521::ecdsa::SigningKey::from_slice(b).ok()))
            }
        };
        Self { secret }
    }

    pub fn pkcs8(&self) -> Vec<u8> {
        let document = match &self.secret {
            Secret::Rsa(key) => key.to_pkcs8_der(),
            Secret::P256(key) => key.to_pkcs8_der(),
            Secret::P384(key) => key.to_pkcs8_der(),
            Secret::P521(key) => key.to_pkcs8_der(),
        };
        document.expect("a PKCS#8 key").as_bytes().to_vec()
    }

    pub fn spki(&self) -> SubjectPublicKeyInfoOwned {
        let document = match &self.secret {
            Secret::Rsa(key) => key.to_public_key().to_public_key_der(),
            Secret::P256(key) => key.verifying_key().to_public_key_der(),
            Secret::P384(key) => key.verifying_key().to_public_key_der(),
            Secret::P521(key) => key.verifying_key().to_public_key_der(),
        };
        SubjectPublicKeyInfoOwned::from_der(document.expect("a public key").as_bytes())
            .expect("an SPKI")
    }

    pub fn algorithm(&self) -> SignatureAlgorithm {
        match self.secret {
            Secret::Rsa(_) => {
                SignatureAlgorithm::new(SignatureScheme::RsaPkcs1v15, DigestAlgorithm::Sha256)
            }
            Secret::P256(_) => {
                SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha256)
            }
            Secret::P384(_) => {
                SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha384)
            }
            Secret::P521(_) => {
                SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha512)
            }
        }
    }

    /// Signs `message` with the key's default algorithm.
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        let digest = self.algorithm().digest.digest(message);
        match &self.secret {
            Secret::Rsa(key) => {
                let padding = rsa::Pkcs1v15Sign::new::<sha2::Sha256>();
                key.sign_with_rng(&mut getrandom::SysRng, padding, &digest)
                    .expect("an RSA signature")
            }
            Secret::P256(key) => {
                let signature: p256::ecdsa::DerSignature =
                    key.sign_prehash(&digest).expect("a signature");
                signature.as_bytes().to_vec()
            }
            Secret::P384(key) => {
                let signature: p384::ecdsa::DerSignature =
                    key.sign_prehash(&digest).expect("a signature");
                signature.as_bytes().to_vec()
            }
            Secret::P521(key) => {
                let signature: p521::ecdsa::DerSignature =
                    key.sign_prehash(&digest).expect("a signature");
                signature.as_bytes().to_vec()
            }
        }
    }
}

#[derive(Sequence)]
struct ValidityMirror {
    not_before: Time,
    not_after: Time,
}

/// TBSCertificate, written out because the x509-cert type cannot be built field by field.
#[derive(Sequence)]
struct TbsMirror {
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT")]
    version: u8,
    serial: SerialNumber,
    signature: AlgorithmIdentifierOwned,
    issuer: Name,
    validity: ValidityMirror,
    subject: Name,
    spki: SubjectPublicKeyInfoOwned,
    #[asn1(context_specific = "3", tag_mode = "EXPLICIT", optional = "true")]
    extensions: Option<Vec<Extension>>,
}

#[derive(Sequence)]
struct CertificateMirror {
    tbs: TbsMirror,
    algorithm: AlgorithmIdentifierOwned,
    signature: BitString,
}

pub fn time(at: SystemTime) -> Time {
    let year_2050 = SystemTime::UNIX_EPOCH + Duration::from_secs(2_524_608_000);
    if at < year_2050 {
        Time::UtcTime(UtcTime::from_system_time(at).expect("a UTC time"))
    } else {
        Time::GeneralTime(GeneralizedTime::from_system_time(at).expect("a generalized time"))
    }
}

fn extension<T: Encode>(kind: const_oid::ObjectIdentifier, critical: bool, value: &T) -> Extension {
    Extension {
        extn_id: kind,
        critical,
        extn_value: OctetString::new(value.to_der().expect("an extension"))
            .expect("an octet string"),
    }
}

fn key_id(spki: &SubjectPublicKeyInfoOwned) -> OctetString {
    OctetString::new(Sha1::digest(spki.subject_public_key.raw_bytes()).to_vec()).expect("a key id")
}

fn uri(url: &str) -> GeneralName {
    GeneralName::UniformResourceIdentifier(Ia5String::new(url).expect("an IA5 URL"))
}

/// What to put in a certificate.
#[derive(Clone, Debug)]
pub struct Profile {
    pub subject: String,
    pub key: KeySpec,
    pub not_before: SystemTime,
    pub not_after: SystemTime,
    pub ca: Option<Option<u8>>,
    pub key_usage: Option<KeyUsages>,
    pub extra_key_usage: Vec<KeyUsages>,
    pub extended_key_usage: Option<(bool, Vec<const_oid::ObjectIdentifier>)>,
    pub ocsp_url: Option<String>,
    pub crl_url: Option<String>,
    pub ocsp_no_check: bool,
}

impl Profile {
    pub fn signer(subject: &str, key: KeySpec, now: SystemTime) -> Self {
        Self {
            subject: format!("CN={subject},O=Pressjet Test,C=US"),
            key,
            not_before: now - DAY,
            not_after: now + 365 * DAY,
            ca: None,
            key_usage: Some(KeyUsages::DigitalSignature),
            extra_key_usage: vec![KeyUsages::NonRepudiation],
            extended_key_usage: None,
            ocsp_url: Some("http://ocsp.pressjet.test/issuing".into()),
            crl_url: Some("http://crl.pressjet.test/issuing.crl".into()),
            ocsp_no_check: false,
        }
    }
}

/// A certificate with its key.
pub struct Issued {
    pub certificate: Certificate,
    pub key: TestKey,
}

impl Issued {
    pub fn software_key(&self, chain: Vec<Certificate>) -> SoftwareKey {
        SoftwareKey::from_pkcs8(&self.key.pkcs8(), self.certificate.clone(), chain)
            .expect("a software key")
    }
}

static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x1000);

/// Issues a certificate for `profile`, signed by `issuer` or self-signed.
pub fn issue(profile: &Profile, issuer: Option<&Issued>) -> Issued {
    let key = TestKey::generate(profile.key);
    let spki = key.spki();
    let certificate = issue_for(
        profile,
        &spki,
        issuer.map_or((&key, None), |issuer| (&issuer.key, Some(issuer))),
    );
    Issued { certificate, key }
}

/// Issues a certificate for a public key held elsewhere, such as in an HSM, signed by `issuer`.
pub fn issue_for_key(
    profile: &Profile,
    spki: &SubjectPublicKeyInfoOwned,
    issuer: &Issued,
) -> Certificate {
    issue_for(profile, spki, (&issuer.key, Some(issuer)))
}

fn issue_for(
    profile: &Profile,
    spki: &SubjectPublicKeyInfoOwned,
    (signing_key, issuer): (&TestKey, Option<&Issued>),
) -> Certificate {
    let spki = spki.clone();
    let subject = Name::from_str(&profile.subject).expect("a name");
    let (issuer_name, issuer_spki) = match issuer {
        Some(issuer) => (
            issuer.certificate.tbs_certificate().subject().clone(),
            issuer.certificate.tbs_certificate().subject_public_key_info().clone(),
        ),
        None => (subject.clone(), spki.clone()),
    };
    let mut extensions = vec![
        extension(
            const_oid::db::rfc5280::ID_CE_SUBJECT_KEY_IDENTIFIER,
            false,
            &SubjectKeyIdentifier(key_id(&spki)),
        ),
        extension(
            const_oid::db::rfc5280::ID_CE_AUTHORITY_KEY_IDENTIFIER,
            false,
            &AuthorityKeyIdentifier {
                key_identifier: Some(key_id(&issuer_spki)),
                authority_cert_issuer: None,
                authority_cert_serial_number: None,
            },
        ),
    ];
    if let Some(path_len) = profile.ca {
        extensions.push(extension(
            const_oid::db::rfc5280::ID_CE_BASIC_CONSTRAINTS,
            true,
            &BasicConstraints { ca: true, path_len_constraint: path_len },
        ));
    }
    if let Some(usage) = profile.key_usage {
        let mut flags: der::flagset::FlagSet<KeyUsages> = usage.into();
        for extra in &profile.extra_key_usage {
            flags |= *extra;
        }
        extensions.push(extension(const_oid::db::rfc5280::ID_CE_KEY_USAGE, true, &KeyUsage(flags)));
    }
    if let Some((critical, purposes)) = &profile.extended_key_usage {
        extensions.push(extension(
            const_oid::db::rfc5280::ID_CE_EXT_KEY_USAGE,
            *critical,
            &ExtendedKeyUsage(purposes.clone()),
        ));
    }
    if let Some(url) = &profile.ocsp_url {
        extensions.push(extension(
            const_oid::db::rfc5280::ID_PE_AUTHORITY_INFO_ACCESS,
            false,
            &AuthorityInfoAccessSyntax(vec![AccessDescription {
                access_method: oid::AD_OCSP,
                access_location: uri(url),
            }]),
        ));
    }
    if let Some(url) = &profile.crl_url {
        extensions.push(extension(
            const_oid::db::rfc5280::ID_CE_CRL_DISTRIBUTION_POINTS,
            false,
            &CrlDistributionPoints(vec![DistributionPoint {
                distribution_point: Some(DistributionPointName::FullName(vec![uri(url)])),
                reasons: None,
                crl_issuer: None,
            }]),
        ));
    }
    if profile.ocsp_no_check {
        extensions.push(extension(oid::OCSP_NOCHECK, false, &der::asn1::Null));
    }
    let algorithm = signing_key.algorithm().identifier().expect("an algorithm");
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tbs = TbsMirror {
        version: 2,
        serial: SerialNumber::new(&serial.to_be_bytes()[serial.leading_zeros() as usize / 8..])
            .expect("a serial"),
        signature: algorithm.clone(),
        issuer: issuer_name,
        validity: ValidityMirror {
            not_before: time(profile.not_before),
            not_after: time(profile.not_after),
        },
        subject,
        spki,
        extensions: Some(extensions),
    };
    let signature = signing_key.sign(&tbs.to_der().expect("a TBS"));
    let certificate = CertificateMirror {
        tbs,
        algorithm,
        signature: BitString::from_bytes(&signature).expect("a bit string"),
    };
    Certificate::from_der(&certificate.to_der().expect("a certificate")).expect("a certificate")
}

/// Root, issuing CA, OCSP responder and time-stamp authority, with revocation state.
pub struct TestPki {
    pub root: Issued,
    pub issuing: Issued,
    pub responder: Issued,
    pub tsa: Issued,
    pub now: SystemTime,
    revoked: Mutex<BTreeMap<Vec<u8>, SystemTime>>,
    clock: Mutex<Option<SystemTime>>,
}

impl TestPki {
    pub fn new() -> Self {
        Self::at(SystemTime::now())
    }

    /// A PKI whose certificates are valid around `now`.
    pub fn at(now: SystemTime) -> Self {
        let mut root = Profile::signer("Pressjet Test Root", KeySpec::P384, now);
        root.subject = "CN=Pressjet Test Root,O=Pressjet Test,C=US".into();
        root.not_before = now - 30 * DAY;
        root.not_after = now + 3650 * DAY;
        root.ca = Some(None);
        root.key_usage = Some(KeyUsages::KeyCertSign);
        root.extra_key_usage = vec![KeyUsages::CRLSign];
        root.ocsp_url = None;
        root.crl_url = None;
        let root = issue(&root, None);

        let mut issuing = Profile::signer("Pressjet Test Issuing CA", KeySpec::P256, now);
        issuing.subject = "CN=Pressjet Test Issuing CA,O=Pressjet Test,C=US".into();
        issuing.not_before = now - 20 * DAY;
        issuing.not_after = now + 1825 * DAY;
        issuing.ca = Some(Some(0));
        issuing.key_usage = Some(KeyUsages::KeyCertSign);
        issuing.extra_key_usage = vec![KeyUsages::CRLSign];
        issuing.ocsp_url = None;
        issuing.crl_url = Some("http://crl.pressjet.test/root.crl".into());
        let issuing = issue(&issuing, Some(&root));

        let mut responder = Profile::signer("Pressjet Test OCSP Responder", KeySpec::P256, now);
        responder.extended_key_usage = Some((false, vec![oid::KP_OCSP_SIGNING]));
        responder.ocsp_url = None;
        responder.crl_url = None;
        responder.ocsp_no_check = true;
        let responder = issue(&responder, Some(&issuing));

        let mut tsa = Profile::signer("Pressjet Test Time-Stamp Authority", KeySpec::P256, now);
        tsa.extended_key_usage = Some((true, vec![oid::KP_TIME_STAMPING]));
        tsa.not_after = now + 3 * 365 * DAY;
        let tsa = issue(&tsa, Some(&issuing));

        Self {
            root,
            issuing,
            responder,
            tsa,
            now,
            revoked: Mutex::new(BTreeMap::new()),
            clock: Mutex::new(None),
        }
    }

    pub fn chain(&self) -> Vec<Certificate> {
        vec![self.issuing.certificate.clone(), self.root.certificate.clone()]
    }

    /// A signer certificate from the issuing CA with the default signer profile.
    pub fn signer(&self, key: KeySpec) -> SoftwareKey {
        self.issue_signer(&Profile::signer("Pressjet Test Signer", key, self.now))
            .software_key(self.chain())
    }

    pub fn issue_signer(&self, profile: &Profile) -> Issued {
        issue(profile, Some(&self.issuing))
    }

    pub fn revoke(&self, certificate: &Certificate, at: SystemTime) {
        self.revoked
            .lock()
            .expect("the revocation list")
            .insert(certificate.tbs_certificate().serial_number().as_bytes().to_vec(), at);
    }

    /// Makes the time-stamp authority and the OCSP responder answer as of `at` instead of the
    /// current time.
    pub fn set_clock(&self, at: Option<SystemTime>) {
        *self.clock.lock().expect("the clock") = at;
    }

    fn status(&self, certificate: &Certificate) -> CertStatus {
        let revoked = self.revoked.lock().expect("the revocation list");
        match revoked.get(certificate.tbs_certificate().serial_number().as_bytes()) {
            Some(at) => CertStatus::Revoked(x509_ocsp::RevokedInfo {
                revocation_time: OcspGeneralizedTime(
                    GeneralizedTime::from_system_time(*at).expect("a time"),
                ),
                revocation_reason: None,
            }),
            None => CertStatus::Good(der::asn1::Null),
        }
    }

    /// An OCSP response about `certificate` from the delegated responder (for certificates of
    /// the issuing CA) or from the root itself (for the issuing CA).
    pub fn ocsp_response(&self, certificate: &Certificate, produced_at: SystemTime) -> Vec<u8> {
        let from_root = certificate.tbs_certificate().issuer()
            == self.root.certificate.tbs_certificate().subject();
        let (signer, issuer, certs) = if from_root {
            (&self.root, &self.root, None)
        } else {
            (&self.responder, &self.issuing, Some(vec![self.responder.certificate.clone()]))
        };
        let at = |time: SystemTime| {
            OcspGeneralizedTime(GeneralizedTime::from_system_time(time).expect("a time"))
        };
        let data = ResponseData {
            version: Version::V1,
            responder_id: ResponderId::ByName(
                signer.certificate.tbs_certificate().subject().clone(),
            ),
            produced_at: at(produced_at),
            responses: vec![SingleResponse {
                cert_id: crate::revocation::cert_id(certificate, &issuer.certificate)
                    .expect("a CertID"),
                cert_status: self.status(certificate),
                this_update: at(produced_at - Duration::from_secs(60)),
                next_update: Some(at(produced_at + 7 * DAY)),
                single_extensions: None,
            }],
            response_extensions: None,
        };
        let signature = signer.key.sign(&data.to_der().expect("response data"));
        let basic = BasicOcspResponse {
            tbs_response_data: data,
            signature_algorithm: signer.key.algorithm().identifier().expect("an algorithm"),
            signature: BitString::from_bytes(&signature).expect("a bit string"),
            certs,
        };
        OcspResponse::successful(basic).expect("a response").to_der().expect("a response")
    }

    /// A CRL from the issuer of `certificate`.
    pub fn crl(&self, certificate: &Certificate, this_update: SystemTime) -> Vec<u8> {
        let from_root = certificate.tbs_certificate().issuer()
            == self.root.certificate.tbs_certificate().subject();
        let issuer = if from_root { &self.root } else { &self.issuing };
        let revoked: Vec<RevokedCert> = self
            .revoked
            .lock()
            .expect("the revocation list")
            .iter()
            .map(|(serial, at)| RevokedCert {
                serial_number: SerialNumber::new(serial).expect("a serial"),
                revocation_date: time(*at),
                crl_entry_extensions: None,
            })
            .collect();
        let tbs: TbsCertList = TbsCertList {
            version: x509_cert::Version::V2,
            signature: issuer.key.algorithm().identifier().expect("an algorithm"),
            issuer: issuer.certificate.tbs_certificate().subject().clone(),
            this_update: time(this_update),
            next_update: Some(time(this_update + 7 * DAY)),
            revoked_certificates: (!revoked.is_empty()).then_some(revoked),
            crl_extensions: None,
        };
        let signature = issuer.key.sign(&tbs.to_der().expect("a TBS CRL"));
        CertificateList {
            tbs_cert_list: tbs,
            signature_algorithm: issuer.key.algorithm().identifier().expect("an algorithm"),
            signature: BitString::from_bytes(&signature).expect("a bit string"),
        }
        .to_der()
        .expect("a CRL")
    }
}

impl Default for TestPki {
    fn default() -> Self {
        Self::new()
    }
}

impl TimestampAuthority for TestPki {
    fn respond(&self, request: &[u8]) -> Result<Vec<u8>> {
        let request = TimeStampReq::from_der(request)
            .map_err(|_| Error::Timestamp("a malformed request".into()))?;
        let now = self.clock.lock().expect("the clock").unwrap_or_else(SystemTime::now);
        let since_epoch = now.duration_since(SystemTime::UNIX_EPOCH).expect("a time after 1970");
        let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let info = TstInfo {
            version: TspVersion::V1,
            policy: const_oid::ObjectIdentifier::new_unwrap("1.3.6.1.4.1.65535.1.1"),
            message_imprint: request.message_imprint,
            // DER integers are minimal: no leading zero bytes.
            serial_number: der::asn1::Int::new(
                &serial.to_be_bytes()[serial.leading_zeros() as usize / 8..],
            )
            .expect("a serial"),
            gen_time: GeneralizedTimeNanos::from_unix_duration(Duration::from_secs(
                since_epoch.as_secs(),
            ))
            .expect("a time"),
            accuracy: None,
            ordering: false,
            nonce: request.nonce,
            tsa: None,
            extensions: None,
        };
        let content = info.to_der()?;
        let key = self.tsa.software_key(self.chain());
        let algorithm = crate::provider::SigningProvider::algorithm(&key);
        let pending = PendingCms::new(
            &algorithm.digest.digest(&content),
            self.tsa.certificate.clone(),
            if request.cert_req { vec![self.issuing.certificate.clone()] } else { Vec::new() },
            algorithm,
            Some((oid::TST_INFO, content)),
            &crate::AlgorithmPolicy::default(),
        )?;
        let signature = crate::provider::SigningProvider::sign_digest(&key, pending.digest())?;
        let token = pending.finish(&signature, &crate::AlgorithmPolicy::default())?;
        let response = TimeStampResp {
            status: x509_tsp::cmpv2::status::PkiStatusInfo {
                status: x509_tsp::cmpv2::status::PkiStatus::Accepted,
                status_string: None,
                fail_info: None,
            },
            time_stamp_token: Some(cms::content_info::ContentInfo::from_der(&token)?),
        };
        Ok(response.to_der()?)
    }
}

impl RevocationSource for TestPki {
    fn ocsp(&self, certificate: &Certificate, _issuer: &Certificate) -> Result<Vec<u8>> {
        // Like a real client, only ask when the certificate names a responder.
        if crate::revocation::ocsp_urls(certificate).is_empty() {
            return Err(Error::Revocation("no OCSP responder".into()));
        }
        let now = self.clock.lock().expect("the clock").unwrap_or_else(SystemTime::now);
        Ok(self.ocsp_response(certificate, now))
    }

    fn crl(&self, certificate: &Certificate) -> Result<Vec<u8>> {
        let now = self.clock.lock().expect("the clock").unwrap_or_else(SystemTime::now);
        Ok(self.crl(certificate, now - Duration::from_secs(60)))
    }
}

/// A one-page PDF for signing tests, written with lopdf so it has a plain cross-reference table.
pub fn sample_pdf(pages: usize) -> Vec<u8> {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut document = Document::with_version("1.7");
    let pages_id = document.new_object_id();
    let font = document.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let mut kids = Vec::new();
    for index in 0..pages.max(1) {
        let content =
            format!("BT /F1 18 Tf 72 720 Td (Pressjet signature test page {}) Tj ET", index + 1);
        let content = document.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        kids.push(Object::Reference(page));
    }
    let count = kids.len() as i64;
    document.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    document.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).expect("a sample PDF");
    bytes
}

/// Makes `Any` from DER for tests that build attributes by hand.
pub fn any(der: &[u8]) -> Any {
    Any::from_der(der).expect("DER")
}
