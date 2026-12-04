//! Keys held by cloud key services: AWS KMS, Azure Key Vault and Google Cloud KMS.
//!
//! Each provider sends the signed-attributes digest to the service's sign operation over a
//! [`Transport`] and returns the signature; the key never leaves the service. Credentials come
//! from a [`Credentials`] source and are kept in wiping buffers; they never appear in errors.
//! As with every provider, the returned signature is verified against the certificate before
//! it is embedded.

use std::fmt;
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use x509_cert::Certificate;
use zeroize::Zeroizing;

use super::SigningProvider;
use crate::algorithm::{Curve, DigestAlgorithm, SignatureAlgorithm, SignatureScheme};
use crate::clock;
use crate::error::{Error, Result};
use crate::key::{PublicKey, ecdsa_raw_to_der};
use crate::transport::Transport;

/// A bearer token for Azure or Google APIs.
pub trait AccessToken: Send + Sync {
    fn token(&self) -> Result<Zeroizing<String>>;
}

/// A token obtained elsewhere (a workload identity, a CLI, a secret store).
pub struct StaticToken(pub Zeroizing<String>);

impl AccessToken for StaticToken {
    fn token(&self) -> Result<Zeroizing<String>> {
        Ok(self.0.clone())
    }
}

/// A token from the cloud instance's metadata service: Google Compute Engine, Cloud Run and GKE
/// (`Google`), or an Azure managed identity (`Azure`).
pub struct MetadataToken<T> {
    pub transport: T,
    pub cloud: MetadataCloud,
}

#[derive(Clone, Copy, Debug)]
pub enum MetadataCloud {
    Google,
    Azure,
}

impl<T: Transport> AccessToken for MetadataToken<T> {
    fn token(&self) -> Result<Zeroizing<String>> {
        let (url, header) = match self.cloud {
            MetadataCloud::Google => (
                "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token",
                ("metadata-flavor", "Google"),
            ),
            MetadataCloud::Azure => (
                "http://169.254.169.254/metadata/identity/oauth2/token?api-version=2018-02-01&resource=https%3A%2F%2Fvault.azure.net",
                ("metadata", "true"),
            ),
        };
        let body = Zeroizing::new(
            self.transport.get(url, &[header])?.into_success("the metadata service")?,
        );
        let parsed: Value = serde_json::from_slice(&body)
            .map_err(|_| Error::Provider("the metadata token is not JSON".into()))?;
        parsed
            .get("access_token")
            .and_then(Value::as_str)
            .map(|token| Zeroizing::new(token.to_owned()))
            .ok_or_else(|| Error::Provider("the metadata service returned no token".into()))
    }
}

/// AWS credentials. The secret and session token are wiped when dropped.
pub struct AwsCredentials {
    pub access_key_id: String,
    pub secret_access_key: Zeroizing<String>,
    pub session_token: Option<Zeroizing<String>>,
}

impl fmt::Debug for AwsCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AwsCredentials")
            .field("access_key_id", &self.access_key_id)
            .finish_non_exhaustive()
    }
}

impl AwsCredentials {
    /// `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and optionally `AWS_SESSION_TOKEN`.
    pub fn from_env() -> Result<Self> {
        let read = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        Ok(Self {
            access_key_id: read("AWS_ACCESS_KEY_ID")
                .ok_or_else(|| Error::Provider("AWS_ACCESS_KEY_ID is not set".into()))?,
            secret_access_key: Zeroizing::new(
                read("AWS_SECRET_ACCESS_KEY")
                    .ok_or_else(|| Error::Provider("AWS_SECRET_ACCESS_KEY is not set".into()))?,
            ),
            session_token: read("AWS_SESSION_TOKEN").map(Zeroizing::new),
        })
    }
}

/// Where the credentials of a provider come from.
pub enum Credentials {
    Aws(AwsCredentials),
    Bearer(Box<dyn AccessToken>),
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

/// `YYYYMMDDTHHMMSSZ` for SigV4.
fn amz_date(time: SystemTime) -> String {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let date = der::DateTime::from_unix_duration(std::time::Duration::from_secs(seconds))
        .unwrap_or(der::DateTime::INFINITY);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        date.year(),
        date.month(),
        date.day(),
        date.hour(),
        date.minutes(),
        date.seconds()
    )
}

/// AWS Signature Version 4 for a request to the path `/` with no query. Returns the headers to
/// send, `authorization` last. `headers` must have lowercase names.
#[allow(clippy::too_many_arguments)]
pub fn sigv4(
    method: &str,
    host: &str,
    headers: &[(&str, &str)],
    payload: &[u8],
    region: &str,
    service: &str,
    credentials: &AwsCredentials,
    time: SystemTime,
) -> Vec<(String, String)> {
    let stamp = amz_date(time);
    let day = &stamp[..8];
    let mut all: Vec<(String, String)> =
        headers.iter().map(|(name, value)| (name.to_string(), value.trim().to_string())).collect();
    all.push(("host".into(), host.into()));
    all.push(("x-amz-date".into(), stamp.clone()));
    if let Some(token) = &credentials.session_token {
        all.push(("x-amz-security-token".into(), token.to_string()));
    }
    all.sort();
    let signed_headers = all.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(";");
    let canonical_headers: String =
        all.iter().map(|(name, value)| format!("{name}:{value}\n")).collect();
    let canonical = format!(
        "{method}\n/\n\n{canonical_headers}\n{signed_headers}\n{}",
        hex(&DigestAlgorithm::Sha256.digest(payload))
    );
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{}",
        hex(&DigestAlgorithm::Sha256.digest(canonical.as_bytes()))
    );
    let secret = Zeroizing::new(format!("AWS4{}", credentials.secret_access_key.as_str()));
    let day_key = Zeroizing::new(hmac_sha256(secret.as_bytes(), day.as_bytes()));
    let region_key = Zeroizing::new(hmac_sha256(&day_key, region.as_bytes()));
    let service_key = Zeroizing::new(hmac_sha256(&region_key, service.as_bytes()));
    let key = Zeroizing::new(hmac_sha256(&service_key, b"aws4_request"));
    let signature = hex(&hmac_sha256(&key, to_sign.as_bytes()));
    all.retain(|(name, _)| name != "host");
    all.push((
        "authorization".into(),
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            credentials.access_key_id
        ),
    ));
    all
}

/// Which cloud service a [`KmsProvider`] calls, and the key there.
#[derive(Clone, Debug)]
pub enum KeyService {
    /// `key_id` is a key ID, ARN or alias; `endpoint` overrides `https://kms.<region>.amazonaws.com/`.
    AwsKms { region: String, key_id: String, endpoint: Option<String> },
    /// `key` is `https://<vault>.vault.azure.net/keys/<name>/<version>`.
    AzureKeyVault { key: String },
    /// `key_version` is
    /// `projects/<p>/locations/<l>/keyRings/<r>/cryptoKeys/<k>/cryptoKeyVersions/<v>`;
    /// `endpoint` overrides `https://cloudkms.googleapis.com`.
    GoogleKms { key_version: String, endpoint: Option<String> },
}

/// A signing key in AWS KMS, Azure Key Vault or Google Cloud KMS.
pub struct KmsProvider<T> {
    service: KeyService,
    credentials: Credentials,
    transport: T,
    certificate: Certificate,
    chain: Vec<Certificate>,
    algorithm: SignatureAlgorithm,
    curve: Option<Curve>,
}

impl<T> fmt::Debug for KmsProvider<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KmsProvider")
            .field("service", &self.service)
            .field("algorithm", &self.algorithm.name())
            .finish_non_exhaustive()
    }
}

impl<T: Transport> KmsProvider<T> {
    /// `algorithm` must be the one the cloud key is configured for; Google's key versions fix it.
    pub fn new(
        service: KeyService,
        credentials: Credentials,
        transport: T,
        certificate: Certificate,
        chain: Vec<Certificate>,
        algorithm: SignatureAlgorithm,
    ) -> Result<Self> {
        let curve =
            match PublicKey::from_spki(certificate.tbs_certificate().subject_public_key_info())? {
                PublicKey::Rsa(_) => None,
                PublicKey::P256(_) => Some(Curve::P256),
                PublicKey::P384(_) => Some(Curve::P384),
                PublicKey::P521(_) => Some(Curve::P521),
            };
        match (&service, &credentials) {
            (KeyService::AwsKms { .. }, Credentials::Aws(_))
            | (
                KeyService::AzureKeyVault { .. } | KeyService::GoogleKms { .. },
                Credentials::Bearer(_),
            ) => {}
            _ => return Err(Error::Provider("the credentials do not fit the key service".into())),
        }
        Ok(Self { service, credentials, transport, certificate, chain, algorithm, curve })
    }

    fn bearer(&self) -> Result<Zeroizing<String>> {
        match &self.credentials {
            Credentials::Bearer(source) => source.token(),
            Credentials::Aws(_) => Err(Error::Provider("a bearer token is needed".into())),
        }
    }

    fn names(&self) -> (&'static str, &'static str) {
        use DigestAlgorithm::{Sha256, Sha384, Sha512};
        use SignatureScheme::{Ecdsa, RsaPkcs1v15, RsaPss};
        match (self.algorithm.scheme, self.algorithm.digest) {
            (RsaPkcs1v15, Sha256) => ("RSASSA_PKCS1_V1_5_SHA_256", "RS256"),
            (RsaPkcs1v15, Sha384) => ("RSASSA_PKCS1_V1_5_SHA_384", "RS384"),
            (RsaPkcs1v15, Sha512) => ("RSASSA_PKCS1_V1_5_SHA_512", "RS512"),
            (RsaPss, Sha256) => ("RSASSA_PSS_SHA_256", "PS256"),
            (RsaPss, Sha384) => ("RSASSA_PSS_SHA_384", "PS384"),
            (RsaPss, Sha512) => ("RSASSA_PSS_SHA_512", "PS512"),
            (Ecdsa, Sha256) => ("ECDSA_SHA_256", "ES256"),
            (Ecdsa, Sha384) => ("ECDSA_SHA_384", "ES384"),
            (Ecdsa, Sha512) => ("ECDSA_SHA_512", "ES512"),
        }
    }

    fn json(response: Vec<u8>, service: &str) -> Result<Value> {
        serde_json::from_slice(&response)
            .map_err(|_| Error::Provider(format!("{service} answered with invalid JSON")))
    }

    fn sign_aws(
        &self,
        region: &str,
        key_id: &str,
        endpoint: Option<&str>,
        digest: &[u8],
    ) -> Result<Vec<u8>> {
        let Credentials::Aws(credentials) = &self.credentials else {
            return Err(Error::Provider("AWS credentials are needed".into()));
        };
        let url =
            endpoint.map_or_else(|| format!("https://kms.{region}.amazonaws.com/"), str::to_owned);
        let (_, host) = crate::transport::url_host(&url)
            .ok_or_else(|| Error::Provider("an invalid KMS endpoint".into()))?;
        let body = json!({
            "KeyId": key_id,
            "Message": STANDARD.encode(digest),
            "MessageType": "DIGEST",
            "SigningAlgorithm": self.names().0,
        })
        .to_string();
        let content_type = "application/x-amz-json-1.1";
        let headers = sigv4(
            "POST",
            &host,
            &[("content-type", content_type), ("x-amz-target", "TrentService.Sign")],
            body.as_bytes(),
            region,
            "kms",
            credentials,
            clock::now(),
        );
        let headers: Vec<(&str, &str)> = headers
            .iter()
            .filter(|(name, _)| name != "content-type")
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let response = self
            .transport
            .post(&url, content_type, &headers, body.as_bytes())?
            .into_success("AWS KMS")?;
        let signature = Self::json(response, "AWS KMS")?
            .get("Signature")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Provider("AWS KMS returned no signature".into()))?;
        STANDARD
            .decode(signature)
            .map_err(|_| Error::Provider("AWS KMS returned an invalid signature".into()))
    }

    fn sign_azure(&self, key: &str, digest: &[u8]) -> Result<Vec<u8>> {
        let url = format!("{}/sign?api-version=7.4", key.trim_end_matches('/'));
        let token = self.bearer()?;
        let authorization = Zeroizing::new(format!("Bearer {}", token.as_str()));
        let body =
            json!({ "alg": self.names().1, "value": URL_SAFE_NO_PAD.encode(digest) }).to_string();
        let response = self
            .transport
            .post(
                &url,
                "application/json",
                &[("authorization", authorization.as_str())],
                body.as_bytes(),
            )?
            .into_success("Azure Key Vault")?;
        let value = Self::json(response, "Azure Key Vault")?
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Provider("Azure Key Vault returned no signature".into()))?;
        let raw = URL_SAFE_NO_PAD
            .decode(value.trim_end_matches('='))
            .map_err(|_| Error::Provider("Azure Key Vault returned an invalid signature".into()))?;
        // Key Vault returns ECDSA signatures as r || s, as JOSE does.
        match self.curve {
            Some(curve) => ecdsa_raw_to_der(curve, &raw),
            None => Ok(raw),
        }
    }

    fn sign_google(
        &self,
        key_version: &str,
        endpoint: Option<&str>,
        digest: &[u8],
    ) -> Result<Vec<u8>> {
        let base = endpoint.unwrap_or("https://cloudkms.googleapis.com");
        let url = format!("{}/v1/{key_version}:asymmetricSign", base.trim_end_matches('/'));
        let field = match self.algorithm.digest {
            DigestAlgorithm::Sha256 => "sha256",
            DigestAlgorithm::Sha384 => "sha384",
            DigestAlgorithm::Sha512 => "sha512",
        };
        let token = self.bearer()?;
        let authorization = Zeroizing::new(format!("Bearer {}", token.as_str()));
        let body = json!({ "digest": { field: STANDARD.encode(digest) } }).to_string();
        let response = self
            .transport
            .post(
                &url,
                "application/json",
                &[("authorization", authorization.as_str())],
                body.as_bytes(),
            )?
            .into_success("Google Cloud KMS")?;
        let parsed = Self::json(response, "Google Cloud KMS")?;
        if parsed.get("name").and_then(Value::as_str).is_some_and(|name| name != key_version) {
            return Err(Error::Provider(
                "Google Cloud KMS signed with a different key version".into(),
            ));
        }
        let signature = parsed
            .get("signature")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Provider("Google Cloud KMS returned no signature".into()))?;
        STANDARD
            .decode(signature)
            .map_err(|_| Error::Provider("Google Cloud KMS returned an invalid signature".into()))
    }
}

impl<T: Transport> SigningProvider for KmsProvider<T> {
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
        match &self.service {
            KeyService::AwsKms { region, key_id, endpoint } => {
                self.sign_aws(region, key_id, endpoint.as_deref(), digest)
            }
            KeyService::AzureKeyVault { key } => self.sign_azure(key, digest),
            KeyService::GoogleKms { key_version, endpoint } => {
                self.sign_google(key_version, endpoint.as_deref(), digest)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigv4_matches_the_aws_get_vanilla_test_vector() {
        // aws-sig-v4-test-suite/get-vanilla.
        let credentials = AwsCredentials {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: Zeroizing::new("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into()),
            session_token: None,
        };
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_440_938_160);
        let headers = sigv4(
            "GET",
            "example.amazonaws.com",
            &[],
            b"",
            "us-east-1",
            "service",
            &credentials,
            time,
        );
        let authorization = &headers.last().unwrap().1;
        assert_eq!(
            authorization,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
             SignedHeaders=host;x-amz-date, \
             Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
    }
}
