use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use deadpool_postgres::Pool;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::Sha256;
use tokio::sync::Notify;
use url::Url;

const MAX_ATTEMPTS: i32 = 5;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Default)]
pub(super) struct Targets(Arc<HashMap<String, Target>>);

struct Target {
    url: Url,
    key: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    url: String,
    secret: String,
}

impl Targets {
    pub(super) fn read() -> std::io::Result<Self> {
        let Some(path) = std::env::var_os("PRESSJET_JOBS_WEBHOOKS_FILE") else {
            return Ok(Self::default());
        };
        let invalid = || std::io::Error::other("Invalid PRESSJET_JOBS_WEBHOOKS_FILE");
        let config: HashMap<String, Config> =
            serde_json::from_slice(&std::fs::read(path)?).map_err(|_| invalid())?;
        let mut targets = HashMap::new();
        for (project, entry) in config {
            let url = Url::parse(&entry.url).map_err(|_| invalid())?;
            let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
            if !(url.scheme() == "https" || url.scheme() == "http" && local)
                || url.host().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err(invalid());
            }
            let key = URL_SAFE_NO_PAD.decode(entry.secret).map_err(|_| invalid())?;
            if key.len() != 32 || !super::valid_token(&project, 64) {
                return Err(invalid());
            }
            targets.insert(project, Target { url, key });
        }
        Ok(Self(Arc::new(targets)))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
}

fn send(agent: &ureq::Agent, target: &Target, id: &str, state: &str) -> bool {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let body = serde_json::json!({
        "type": format!("job.{state}"), "id": id,
        "status": state, "url": format!("/v1/jobs/{id}"),
    })
    .to_string();
    let mut signature = Hmac::<Sha256>::new_from_slice(&target.key).expect("valid secret");
    signature.update(format!("{seconds}.").as_bytes());
    signature.update(body.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(signature.finalize().into_bytes());
    agent
        .post(target.url.as_str())
        .header("content-type", "application/json")
        .header("pressjet-webhook-timestamp", seconds.to_string())
        .header("pressjet-webhook-signature", format!("v1={signature}"))
        .send(body.as_bytes())
        .is_ok_and(|response| response.status().is_success())
}

pub(super) async fn deliver(database: Pool, targets: Targets, outbox: Arc<Notify>) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .max_redirects(0)
        .proxy(None)
        .build()
        .into();
    loop {
        match deliver_one(&database, &targets, &agent).await {
            Ok(true) => {}
            Ok(false) => {
                tokio::select! {
                    _ = outbox.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(350)) => {}
                }
            }
            Err(error) => {
                eprintln!("PressJet webhook delivery: {error}");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

async fn deliver_one(
    database: &Pool,
    targets: &Targets,
    agent: &ureq::Agent,
) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    let client = database.get().await?;
    let lease = REQUEST_TIMEOUT.as_secs_f64() + 5.0;
    let Some(row) = client.query_opt(
        "WITH next AS (
             SELECT id FROM pressjet_jobs WHERE webhook_state IN ('queued','sending')
               AND webhook_ready_at <= clock_timestamp()
             ORDER BY webhook_ready_at, id LIMIT 1 FOR UPDATE SKIP LOCKED
         ) UPDATE pressjet_jobs j SET webhook_state = 'sending', webhook_attempts = webhook_attempts + 1,
             webhook_ready_at = clock_timestamp() + make_interval(secs => $1)
         FROM next WHERE j.id = next.id
         RETURNING j.id, j.project, j.state, j.webhook_attempts",
        &[&lease],
    ).await? else { return Ok(false) };
    let id: String = row.get("id");
    let project: &str = row.get("project");
    let state: String = row.get("state");
    let attempts: i32 = row.get("webhook_attempts");
    drop(client);

    let delivered = if attempts <= MAX_ATTEMPTS && targets.contains(project) {
        let target_project = project.to_owned();
        let targets = targets.clone();
        let agent = agent.clone();
        let id = id.clone();
        tokio::task::spawn_blocking(move || send(&agent, &targets.0[&target_project], &id, &state))
            .await?
    } else {
        false
    };
    let (state, delay) = if delivered {
        ("delivered", 0.0)
    } else if attempts >= MAX_ATTEMPTS || !targets.contains(project) {
        ("failed", 0.0)
    } else {
        let jitter = f64::from(id.as_bytes()[0] % 13) / 10.0;
        ("queued", 2_f64.powi(attempts) + jitter)
    };
    database
        .get()
        .await?
        .execute(
            "UPDATE pressjet_jobs SET webhook_state = $3,
             webhook_ready_at = clock_timestamp() + make_interval(secs => $4)
         WHERE id = $1 AND webhook_attempts = $2 AND webhook_state = 'sending'",
            &[&id, &attempts, &state, &delay],
        )
        .await?;
    Ok(true)
}
