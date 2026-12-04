//! Signing with a key generated inside a PKCS#11 token. Runs when `PRESSJET_PKCS11_MODULE`
//! names a module with an initialized token, as `scripts/check-pkcs11.sh` sets up with SoftHSM2:
//! `PRESSJET_PKCS11_TOKEN` (label) and `PRESSJET_PKCS11_PIN` (user PIN).
#![cfg(feature = "pkcs11")]

use cryptoki::context::{CInitializeArgs, CInitializeFlags, Pkcs11};
use cryptoki::mechanism::Mechanism;
use cryptoki::object::{Attribute, KeyType, ObjectClass};
use cryptoki::session::UserType;
use cryptoki::types::AuthPin;
use der::{Decode, Encode};
use pressjet_pades::provider::pkcs11::Pkcs11Key;
use pressjet_pades::testkit::{KeySpec, Profile, TestPki, issue_for_key, sample_pdf};
use pressjet_pades::{
    AlgorithmPolicy, DigestAlgorithm, Level, Services, SignatureAlgorithm, SignatureOptions,
    SignatureScheme, TrustStore, ValidationPolicy, sign, validate,
};
use spki::SubjectPublicKeyInfoOwned;

fn settings() -> Option<(String, String, String)> {
    Some((
        std::env::var("PRESSJET_PKCS11_MODULE").ok()?,
        std::env::var("PRESSJET_PKCS11_TOKEN").ok()?,
        std::env::var("PRESSJET_PKCS11_PIN").ok()?,
    ))
}

/// Generates a key pair in the token and returns its public key as an SPKI.
fn generate(
    module: &str,
    token: &str,
    pin: &str,
    label: &str,
    rsa: bool,
) -> SubjectPublicKeyInfoOwned {
    let context = Pkcs11::new(module).unwrap();
    match context.initialize(CInitializeArgs::new(CInitializeFlags::OS_LOCKING_OK)) {
        Ok(())
        | Err(cryptoki::error::Error::Pkcs11(
            cryptoki::error::RvError::CryptokiAlreadyInitialized,
            _,
        )) => {}
        Err(error) => panic!("{error}"),
    }
    let slot = context
        .get_slots_with_token()
        .unwrap()
        .into_iter()
        .find(|slot| context.get_token_info(*slot).unwrap().label().trim_end() == token)
        .unwrap();
    let session = context.open_rw_session(slot).unwrap();
    session.login(UserType::User, Some(&AuthPin::new(pin.into()))).unwrap();
    let common = [Attribute::Token(true), Attribute::Label(label.as_bytes().to_vec())];
    let private = [
        &common[..],
        &[
            Attribute::Private(true),
            Attribute::Sign(true),
            Attribute::Sensitive(true),
            Attribute::Extractable(false),
        ],
    ]
    .concat();
    if rsa {
        let public = [
            &common[..],
            &[
                Attribute::ModulusBits(2048.into()),
                Attribute::PublicExponent(vec![1, 0, 1]),
                Attribute::Verify(true),
            ],
        ]
        .concat();
        let (public, _) =
            session.generate_key_pair(&Mechanism::RsaPkcsKeyPairGen, &public, &private).unwrap();
        let attributes = session
            .get_attributes(
                public,
                &[
                    cryptoki::object::AttributeType::Modulus,
                    cryptoki::object::AttributeType::PublicExponent,
                ],
            )
            .unwrap();
        let (mut modulus, mut exponent) = (Vec::new(), Vec::new());
        for attribute in attributes {
            match attribute {
                Attribute::Modulus(value) => modulus = value,
                Attribute::PublicExponent(value) => exponent = value,
                _ => {}
            }
        }
        let key = rsa::PublicKey::new(
            rsa::BoxedUint::from_be_slice_vartime(&modulus),
            rsa::BoxedUint::from_be_slice_vartime(&exponent),
        )
        .unwrap();
        use rsa::pkcs8::EncodePublicKey;
        SubjectPublicKeyInfoOwned::from_der(key.to_public_key_der().unwrap().as_bytes()).unwrap()
    } else {
        // P-256: the curve's DER OID as CKA_EC_PARAMS.
        let parameters =
            const_oid::ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7").to_der().unwrap();
        let public = [
            &common[..],
            &[
                Attribute::EcParams(parameters),
                Attribute::Verify(true),
                Attribute::KeyType(KeyType::EC),
            ],
        ]
        .concat();
        let private = [
            &private[..],
            &[Attribute::KeyType(KeyType::EC), Attribute::Class(ObjectClass::PRIVATE_KEY)],
        ]
        .concat();
        let (public, _) =
            session.generate_key_pair(&Mechanism::EccKeyPairGen, &public, &private).unwrap();
        let point = session
            .get_attributes(public, &[cryptoki::object::AttributeType::EcPoint])
            .unwrap()
            .into_iter()
            .find_map(|attribute| match attribute {
                Attribute::EcPoint(value) => Some(value),
                _ => None,
            })
            .unwrap();
        // CKA_EC_POINT is a DER OCTET STRING around the SEC1 point.
        let point = der::asn1::OctetString::from_der(&point).unwrap();
        let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(point.as_bytes()).unwrap();
        use p256::pkcs8::EncodePublicKey;
        SubjectPublicKeyInfoOwned::from_der(key.to_public_key_der().unwrap().as_bytes()).unwrap()
    }
}

#[test]
fn a_token_key_signs_pdfs_that_validate() {
    let Some((module, token, pin)) = settings() else {
        eprintln!("PRESSJET_PKCS11_MODULE is not set; skipping");
        return;
    };
    let pki = TestPki::new();
    let policy = ValidationPolicy::new(TrustStore::new(vec![pki.root.certificate.clone()]));
    for (label, rsa) in [("pressjet-rsa", true), ("pressjet-ec", false)] {
        let spki = generate(&module, &token, &pin, label, rsa);
        let certificate = issue_for_key(
            &Profile::signer("Pressjet HSM Signer", KeySpec::P256, pki.now),
            &spki,
            &pki.issuing,
        );
        let key =
            Pkcs11Key::open(&module, &token, &pin, label, Some(certificate), pki.chain()).unwrap();
        let algorithms: Vec<SignatureAlgorithm> = if rsa {
            vec![
                SignatureAlgorithm::new(SignatureScheme::RsaPkcs1v15, DigestAlgorithm::Sha256),
                SignatureAlgorithm::new(SignatureScheme::RsaPss, DigestAlgorithm::Sha384),
            ]
        } else {
            vec![SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha256)]
        };
        let mut key = Some(key);
        for algorithm in algorithms {
            let provider = key.take().unwrap().with_algorithm(algorithm).unwrap();
            let options = SignatureOptions { name: Some("HSM".into()), ..Default::default() };
            let signed = sign(
                &sample_pdf(1),
                &options,
                Level::BT,
                &provider,
                Services { timestamps: Some(&pki), revocation: None, trust: None },
                &AlgorithmPolicy::default(),
            )
            .unwrap();
            let report = validate(&signed, &policy, Some(&pki)).unwrap();
            assert!(report.valid, "{label} {}: {report:#?}", algorithm.name());
            key = Some(provider);
        }
    }
}
