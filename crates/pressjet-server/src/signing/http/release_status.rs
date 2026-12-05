use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::super::App;
use super::{Failure, Result, cloud_team};

const REPOSITORY: &str = "https://github.com/tonysantana1492/pressjet";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
static RELEASE: Mutex<Option<(Instant, Option<String>)>> = Mutex::const_new(None);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

fn latest() -> Option<String> {
    let agent = crate::webhook_transport::agent(Duration::from_secs(6));
    let mut response = agent
        .get("https://api.github.com/repos/tonysantana1492/pressjet/releases/latest")
        .header("User-Agent", "PressJet-Cloud")
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?;
    let data = response.body_mut().with_config().limit(256 * 1024).read_to_vec().ok()?;
    let release: Release = serde_json::from_slice(&data).ok()?;
    let tag = release.tag_name;
    ((1..=48).contains(&tag.len())
        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)))
    .then_some(tag)
}

pub(super) async fn get(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    cloud_team::admin(&app, &headers).await?;
    let mut cache = RELEASE.lock().await;
    if cache.as_ref().is_none_or(|(when, result)| {
        when.elapsed() >= Duration::from_secs(if result.is_some() { 600 } else { 60 })
    }) {
        let tag = tokio::task::spawn_blocking(latest).await.map_err(|_| Failure::internal())?;
        *cache = Some((Instant::now(), tag));
    }
    let tag = cache.as_ref().and_then(|(_, result)| result.as_deref());
    Ok(Json(json!({
        "installedVersion":CURRENT,
        "latestRelease":tag,
        "releaseUrl": tag.map_or_else(||format!("{REPOSITORY}/releases"),|tag|format!("{REPOSITORY}/releases/tag/{tag}")),
    })))
}
