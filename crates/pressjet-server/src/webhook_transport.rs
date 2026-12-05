use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use url::Url;

pub(crate) fn target(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
    ((url.scheme() == "https" || url.scheme() == "http" && loopback)
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .proxy(None)
        .build()
        .into()
}

pub(crate) fn send(agent: &ureq::Agent, url: &Url, key: &[u8], body: &[u8]) -> bool {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let mut signer = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    signer.update(format!("{seconds}.").as_bytes());
    signer.update(body);
    let signature = URL_SAFE_NO_PAD.encode(signer.finalize().into_bytes());
    agent
        .post(url.as_str())
        .header("content-type", "application/json")
        .header("pressjet-webhook-timestamp", seconds.to_string())
        .header("pressjet-webhook-signature", format!("v1={signature}"))
        .send(body)
        .is_ok_and(|response| response.status().is_success())
}
