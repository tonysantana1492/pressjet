use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

use super::optional;

const CSC_FILE: &str = "PRESSJET_CLOUD_CSC_PROVIDERS_FILE";
const EID_WIDGET: &str = "PRESSJET_CLOUD_EIDEASY_WIDGET_URL";

#[derive(Default)]
pub(super) struct Providers {
    pub csc: BTreeMap<String, Csc>,
    pub eid_widget: Option<Url>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Csc {
    #[serde(rename = "signHashUrl")]
    sign_hash_url: String,
    pub workspaces: Vec<String>,
    pub oauth: Option<CscOAuth>,
    #[serde(rename = "assuranceAnchorsFile")]
    assurance_anchors_file: Option<String>,
    #[serde(skip)]
    assurance_trust: Option<pressjet_pades::TrustStore>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CscOAuth {
    pub label: String,
    authorize_url: String,
    token_url: String,
    client_id: String,
    client_secret: Option<String>,
    credentials: BTreeMap<String, CscCredential>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CscCredential {
    pub credential_id: String,
    pub certificate: String,
    #[serde(default)]
    pub chain: Vec<String>,
}

impl CscOAuth {
    fn valid(&self, local: bool) -> bool {
        let length = |text: &str| {
            !text.is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
        };
        let certificate = |value: &str| {
            value.len() <= 16384 && STANDARD.decode(value).is_ok_and(|der| !der.is_empty())
        };
        self.label.chars().count() <= 80
            && length(&self.label)
            && endpoint(&self.authorize_url, local).is_some()
            && endpoint(&self.token_url, local).is_some()
            && length(&self.client_id)
            && self.client_secret.as_deref().is_none_or(length)
            && !self.credentials.is_empty()
            && self.credentials.iter().all(|(hash, item)| {
                length(&item.credential_id)
                    && certificate(&item.certificate)
                    && STANDARD
                        .decode(&item.certificate)
                        .is_ok_and(|der| super::digest(&der) == *hash)
                    && item.chain.len() <= 6
                    && item.chain.iter().all(|value| certificate(value))
            })
    }

    pub fn credential(&self, fingerprint: &str) -> Option<&CscCredential> {
        self.credentials.get(fingerprint)
    }

    pub fn start(
        &self,
        callback: &str,
        verifier: &str,
        state: &str,
        credential: &str,
        digest: &str,
    ) -> Option<Url> {
        let mut url = Url::parse(&self.authorize_url).ok()?;
        let digest = URL_SAFE_NO_PAD.encode(STANDARD.decode(digest).ok()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", &self.client_id),
            ("redirect_uri", callback),
            ("scope", "credential"),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("state", state),
            ("credentialID", credential),
            ("numSignatures", "1"),
            ("hashes", &digest),
            ("hashAlgorithmOID", "2.16.840.1.101.3.4.2.1"),
        ]);
        Some(url)
    }

    pub fn exchange(
        &self,
        callback: &str,
        code: &str,
        verifier: &str,
    ) -> Result<Zeroizing<String>, &'static str> {
        let agent = crate::webhook_transport::agent(Duration::from_secs(8));
        let mut body = vec![
            ("grant_type", "authorization_code"),
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", callback),
            ("code", code),
            ("code_verifier", verifier),
        ];
        if let Some(secret) = &self.client_secret {
            body.push(("client_secret", secret));
        }
        let body = Zeroizing::new(
            url::form_urlencoded::Serializer::new(String::new()).extend_pairs(body).finish(),
        );
        let mut response = agent
            .post(&self.token_url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(body.as_bytes())
            .map_err(|_| "csc_token_exchange_failed")?;
        if response.status().as_u16() != 200 {
            return Err("csc_token_exchange_failed");
        }
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
            token_type: String,
            scope: Option<String>,
        }
        let bytes = Zeroizing::new(
            response
                .body_mut()
                .with_config()
                .limit(32768)
                .read_to_vec()
                .map_err(|_| "csc_token_exchange_failed")?,
        );
        let token: Token =
            serde_json::from_slice(&bytes).map_err(|_| "csc_token_exchange_failed")?;
        if !token.token_type.eq_ignore_ascii_case("bearer")
            || token.scope.as_deref().is_some_and(|scope| {
                !scope.split_ascii_whitespace().any(|word| word == "credential")
            })
            || !(1..=4096).contains(&token.access_token.len())
            || !token.access_token.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err("csc_token_exchange_failed");
        }
        Ok(Zeroizing::new(token.access_token))
    }
}

fn endpoint(value: &str, local: bool) -> Option<Url> {
    crate::webhook_transport::target(value).filter(|url| {
        (url.scheme() == "https" || local) && url.query().is_none() && url.port() != Some(0)
    })
}

pub(super) fn read(panel_origin: &str) -> Result<Providers, String> {
    let local = panel_origin.starts_with("http://");
    let mut providers = Providers::default();
    if let Some(path) = optional(CSC_FILE)? {
        let mut bytes = Zeroizing::new(Vec::new());
        std::fs::File::open(path)
            .and_then(|file| file.take(262145).read_to_end(&mut bytes))
            .map_err(|_| format!("Cannot read {CSC_FILE}"))?;
        if bytes.len() > 262144 {
            return Err(format!("Invalid {CSC_FILE}"));
        }
        providers.csc =
            serde_json::from_slice(&bytes).map_err(|_| format!("Invalid {CSC_FILE}"))?;
        for provider in providers.csc.values_mut() {
            if let Some(path) = &provider.assurance_anchors_file {
                let mut pem = Vec::new();
                std::fs::File::open(path)
                    .and_then(|file| file.take(262145).read_to_end(&mut pem))
                    .map_err(|_| {
                        format!("Cannot read the approved signing anchors in {CSC_FILE}")
                    })?;
                if pem.len() > 262144 || provider.oauth.is_none() {
                    return Err(format!("Invalid assurance settings in {CSC_FILE}"));
                }
                provider.assurance_trust = Some(
                    pressjet_pades::TrustStore::from_bytes(&pem)
                        .map_err(|_| format!("Invalid approved signing anchors in {CSC_FILE}"))?,
                );
            }
        }
        if providers.csc.iter().any(|(id, provider)| {
            id.is_empty()
                || id.len() > 64
                || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
                || provider.workspaces.is_empty()
                || provider
                    .workspaces
                    .iter()
                    .any(|workspace| workspace.is_empty() || workspace.len() > 128)
                || provider.oauth.as_ref().is_some_and(|oauth| !oauth.valid(local))
                || !endpoint(&provider.sign_hash_url, local)
                    .is_some_and(|url| url.path().ends_with("/signatures/signHash"))
        }) {
            return Err(format!("Invalid {CSC_FILE}"));
        }
    }
    if let Some(value) = optional(EID_WIDGET)? {
        providers.eid_widget = Some(endpoint(&value, local).filter(|url| {
            let host = matches!(url.host_str(), Some("test.eideasy.com" | "id.eideasy.com"));
            let fixture = local && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
            let slug = |text: &str| !text.is_empty() && text.len() <= 128
                && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
            (host || fixture)
                && url.path_segments().is_some_and(|parts| {
                    let parts: Vec<_> = parts.collect();
                    matches!(parts.as_slice(), ["signatures","integration",client,method] if slug(client) && slug(method))
                })
        }).ok_or_else(|| format!("Invalid {EID_WIDGET}"))?);
    }
    Ok(providers)
}

#[derive(Deserialize)]
struct SignatureResult {
    signatures: Vec<String>,
}

impl Csc {
    pub fn approved_pins(&self, qualified: bool) -> Vec<&str> {
        self.oauth
            .iter()
            .flat_map(|oauth| oauth.credentials.keys())
            .filter(|pin| self.verified_credential(pin, qualified).is_some())
            .map(String::as_str)
            .collect()
    }

    pub fn assurance_enabled(&self) -> bool {
        self.assurance_trust.as_ref().is_some_and(|trust| !trust.is_empty())
    }

    pub fn verified_credential(
        &self,
        fingerprint: &str,
        qualified: bool,
    ) -> Option<&CscCredential> {
        let trust = self.assurance_trust.as_ref()?;
        let enrollment = self.oauth.as_ref()?.credential(fingerprint)?;
        let leaf = STANDARD.decode(&enrollment.certificate).ok()?;
        let chain = enrollment
            .chain
            .iter()
            .map(|item| STANDARD.decode(item))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        pressjet_pades::assurance::verify_signing_credential(&leaf, &chain, trust, qualified)
            .ok()?;
        Some(enrollment)
    }

    pub fn binding(&self, fingerprint: &str) -> Option<String> {
        let oauth = self.oauth.as_ref()?;
        let credential = oauth.credential(fingerprint)?;
        Some(super::digest(
            json!([
                self.sign_hash_url,
                oauth.authorize_url,
                oauth.token_url,
                oauth.client_id,
                credential.credential_id,
                fingerprint
            ])
            .to_string()
            .as_bytes(),
        ))
    }

    pub fn sign(
        &self,
        access_token: Zeroizing<String>,
        sad: Option<Zeroizing<String>>,
        credential: &str,
        digest: &str,
        request: &str,
    ) -> Result<String, &'static str> {
        let mut body = json!({
            "credentialID": credential, "hashes": [digest],
            "hashAlgorithmOID": "2.16.840.1.101.3.4.2.1", "signAlgo": "1.2.840.113549.1.1.1",
            "operationMode": "S", "clientData": request,
        });
        if let Some(sad) = sad.as_ref() {
            body["SAD"] = json!(&**sad);
        }
        let body = Zeroizing::new(body.to_string());
        let authorization = Zeroizing::new(format!("Bearer {}", *access_token));
        let agent = crate::webhook_transport::agent(Duration::from_secs(8));
        let response = agent
            .post(&self.sign_hash_url)
            .header("Authorization", &*authorization)
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
            .map_err(|error| match error {
                ureq::Error::StatusCode(400 | 401 | 403) => "csc_authorization_rejected",
                _ => "csc_result_unavailable",
            })?;
        if response.status().as_u16() != 200 {
            return Err("csc_result_unavailable");
        }
        let mut response = response;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(16384)
            .read_to_vec()
            .map_err(|_| "csc_result_unavailable")?;
        let result: SignatureResult =
            serde_json::from_slice(&bytes).map_err(|_| "csc_result_unavailable")?;
        let [signature] = result.signatures.as_slice() else {
            return Err("csc_result_unavailable");
        };
        if signature.len() > 4096
            || !STANDARD.decode(signature).is_ok_and(|bytes| (256..=1024).contains(&bytes.len()))
        {
            return Err("csc_result_unavailable");
        }
        Ok(signature.clone())
    }
}
