use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;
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
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(262145).read_to_end(&mut bytes))
            .map_err(|_| format!("Cannot read {CSC_FILE}"))?;
        if bytes.len() > 262144 {
            return Err(format!("Invalid {CSC_FILE}"));
        }
        providers.csc =
            serde_json::from_slice(&bytes).map_err(|_| format!("Invalid {CSC_FILE}"))?;
        if providers.csc.iter().any(|(id, provider)| {
            id.is_empty()
                || id.len() > 64
                || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
                || provider.workspaces.is_empty()
                || provider
                    .workspaces
                    .iter()
                    .any(|workspace| workspace.is_empty() || workspace.len() > 128)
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
    pub fn sign(
        &self,
        access_token: Zeroizing<String>,
        sad: Zeroizing<String>,
        credential: &str,
        digest: &str,
        request: &str,
    ) -> Result<String, &'static str> {
        let body = Zeroizing::new(
            json!({
                "credentialID": credential, "SAD": &*sad, "hashes": [digest],
                "hashAlgorithmOID": "2.16.840.1.101.3.4.2.1", "signAlgo": "1.2.840.113549.1.1.1",
                "operationMode": "S", "clientData": request,
            })
            .to_string(),
        );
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
