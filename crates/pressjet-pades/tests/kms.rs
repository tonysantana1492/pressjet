//! The cloud key providers against in-process stand-ins for AWS KMS, Azure Key Vault and Google
//! Cloud KMS: each checks the request the provider sends, signs the digest with a local key the
//! way the service would, and the resulting PDF must validate.

use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use pressjet_pades::provider::remote::{
    AwsCredentials, Credentials, KeyService, KmsProvider, StaticToken,
};
use pressjet_pades::testkit::{KeySpec, TestPki, sample_pdf};
use pressjet_pades::transport::{Response, Transport};
use pressjet_pades::{
    AlgorithmPolicy, DigestAlgorithm, Error, Level, Services, SignatureAlgorithm, SignatureOptions,
    SignatureScheme, SigningProvider, SoftwareKey, TrustStore, ValidationPolicy, sign, validate,
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
enum Cloud {
    Aws,
    Azure,
    Google,
}

/// A URL and its headers, as the stand-in received them.
type Request = (String, Vec<(String, String)>);

/// Plays the cloud service: checks the request and signs with the key it holds.
struct Service {
    cloud: Cloud,
    key: SoftwareKey,
    requests: Mutex<Vec<Request>>,
}

impl Transport for Service {
    fn post(
        &self,
        url: &str,
        content_type: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> pressjet_pades::Result<Response> {
        let headers: Vec<(String, String)> =
            headers.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        self.requests.lock().unwrap().push((url.to_owned(), headers.clone()));
        let header = |name: &str| {
            headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
        };
        let request: Value = serde_json::from_slice(body).unwrap();
        let digest = match self.cloud {
            Cloud::Aws => {
                assert_eq!(url, "https://kms.eu-west-1.amazonaws.com/");
                assert_eq!(content_type, "application/x-amz-json-1.1");
                assert_eq!(header("x-amz-target").as_deref(), Some("TrentService.Sign"));
                let authorization = header("authorization").unwrap();
                assert!(
                    authorization.starts_with("AWS4-HMAC-SHA256 Credential=AKIDTEST/"),
                    "{authorization}"
                );
                assert!(authorization.contains("/eu-west-1/kms/aws4_request"));
                assert!(header("x-amz-security-token").is_some());
                assert_eq!(request["MessageType"], "DIGEST");
                assert_eq!(request["KeyId"], "alias/pressjet");
                assert_eq!(request["SigningAlgorithm"], "ECDSA_SHA_256");
                STANDARD.decode(request["Message"].as_str().unwrap()).unwrap()
            }
            Cloud::Azure => {
                assert_eq!(
                    url,
                    "https://pressjet.vault.azure.net/keys/signer/1/sign?api-version=7.4"
                );
                assert_eq!(header("authorization").as_deref(), Some("Bearer azure-token"));
                assert_eq!(request["alg"], "ES256");
                URL_SAFE_NO_PAD.decode(request["value"].as_str().unwrap()).unwrap()
            }
            Cloud::Google => {
                assert_eq!(
                    url,
                    "https://cloudkms.googleapis.com/v1/projects/p/locations/global/keyRings/r/cryptoKeys/k/cryptoKeyVersions/1:asymmetricSign"
                );
                assert_eq!(header("authorization").as_deref(), Some("Bearer google-token"));
                STANDARD.decode(request["digest"]["sha256"].as_str().unwrap()).unwrap()
            }
        };
        let signature = self.key.sign_digest(&digest).unwrap();
        let body = match self.cloud {
            Cloud::Aws => {
                json!({ "KeyId": "arn:aws:kms:eu-west-1:1:key/x", "Signature": STANDARD.encode(&signature), "SigningAlgorithm": "ECDSA_SHA_256" })
            }
            Cloud::Azure => {
                // Key Vault answers with r || s.
                let raw = p256::ecdsa::Signature::from_der(&signature).unwrap().to_bytes();
                json!({ "kid": "https://pressjet.vault.azure.net/keys/signer/1", "value": URL_SAFE_NO_PAD.encode(raw) })
            }
            Cloud::Google => json!({
                "signature": STANDARD.encode(&signature),
                "name": "projects/p/locations/global/keyRings/r/cryptoKeys/k/cryptoKeyVersions/1"
            }),
        };
        Ok(Response {
            status: 200,
            content_type: Some("application/json".into()),
            body: body.to_string().into_bytes(),
        })
    }

    fn get(&self, _url: &str, _headers: &[(&str, &str)]) -> pressjet_pades::Result<Response> {
        unreachable!("no provider reads anything")
    }
}

fn credentials(cloud: Cloud) -> Credentials {
    match cloud {
        Cloud::Aws => Credentials::Aws(AwsCredentials {
            access_key_id: "AKIDTEST".into(),
            secret_access_key: Zeroizing::new("secret".into()),
            session_token: Some(Zeroizing::new("session".into())),
        }),
        Cloud::Azure => {
            Credentials::Bearer(Box::new(StaticToken(Zeroizing::new("azure-token".into()))))
        }
        Cloud::Google => {
            Credentials::Bearer(Box::new(StaticToken(Zeroizing::new("google-token".into()))))
        }
    }
}

fn key_service(cloud: Cloud) -> KeyService {
    match cloud {
        Cloud::Aws => KeyService::AwsKms {
            region: "eu-west-1".into(),
            key_id: "alias/pressjet".into(),
            endpoint: None,
        },
        Cloud::Azure => KeyService::AzureKeyVault {
            key: "https://pressjet.vault.azure.net/keys/signer/1".into(),
        },
        Cloud::Google => KeyService::GoogleKms {
            key_version: "projects/p/locations/global/keyRings/r/cryptoKeys/k/cryptoKeyVersions/1"
                .into(),
            endpoint: None,
        },
    }
}

#[test]
fn each_cloud_key_service_signs_a_pdf_that_validates() {
    let pki = TestPki::new();
    let policy = ValidationPolicy::new(TrustStore::new(vec![pki.root.certificate.clone()]));
    let algorithm = SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha256);
    for cloud in [Cloud::Aws, Cloud::Azure, Cloud::Google] {
        let held = pki.signer(KeySpec::P256);
        let certificate = held.certificate().clone();
        let service = Service { cloud, key: held, requests: Mutex::new(Vec::new()) };
        let provider = KmsProvider::new(
            key_service(cloud),
            credentials(cloud),
            service,
            certificate,
            pki.chain(),
            algorithm,
        )
        .unwrap();
        let options = SignatureOptions { name: Some("Cloud".into()), ..Default::default() };
        let signed = sign(
            &sample_pdf(1),
            &options,
            Level::BB,
            &provider,
            Services::default(),
            &AlgorithmPolicy::default(),
        )
        .unwrap();
        let report = validate(&signed, &policy, Some(&pki)).unwrap();
        assert!(report.valid, "{report:#?}");
        let debug = format!("{provider:?}");
        assert!(!debug.contains("secret") && !debug.contains("token"), "{debug}");
    }
}

#[test]
fn a_key_that_does_not_match_the_certificate_is_refused() {
    let pki = TestPki::new();
    let held = pki.signer(KeySpec::P256);
    let other = pki.signer(KeySpec::P256);
    let service = Service { cloud: Cloud::Google, key: held, requests: Mutex::new(Vec::new()) };
    let algorithm = SignatureAlgorithm::new(SignatureScheme::Ecdsa, DigestAlgorithm::Sha256);
    let provider = KmsProvider::new(
        key_service(Cloud::Google),
        credentials(Cloud::Google),
        service,
        other.certificate().clone(),
        pki.chain(),
        algorithm,
    )
    .unwrap();
    let error = sign(
        &sample_pdf(1),
        &SignatureOptions::default(),
        Level::BB,
        &provider,
        Services::default(),
        &AlgorithmPolicy::default(),
    )
    .unwrap_err();
    assert!(matches!(error, Error::Provider(_)), "{error}");
    // Credentials of the wrong kind are refused up front.
    let service = Service {
        cloud: Cloud::Aws,
        key: pki.signer(KeySpec::P256),
        requests: Mutex::new(Vec::new()),
    };
    assert!(
        KmsProvider::new(
            key_service(Cloud::Aws),
            credentials(Cloud::Google),
            service,
            other.certificate().clone(),
            vec![],
            algorithm
        )
        .is_err()
    );
}
