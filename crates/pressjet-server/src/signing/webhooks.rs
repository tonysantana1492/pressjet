use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::json;
use tokio::task::JoinSet;
use url::Url;
use zeroize::Zeroizing;

use crate::webhook_transport;

use super::{Database, Project, digest};

const CONFIG_BYTES: u64 = 512 * 1024;
const MAX_ATTEMPTS: i32 = 5;
const SLOTS: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    url: String,
    secret: String,
}

struct Target {
    project: String,
    id: String,
    url: Url,
    url_sha: String,
    key: Zeroizing<Vec<u8>>,
}

pub(super) struct Targets(Vec<Target>);

pub(super) fn target_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

impl Targets {
    pub fn read() -> io::Result<Self> {
        let Some(path) = std::env::var_os("PRESSJET_SIGNING_WEBHOOKS_FILE") else {
            return Ok(Self(Vec::new()));
        };
        let invalid = || io::Error::other("Invalid PRESSJET_SIGNING_WEBHOOKS_FILE");
        let mut file = std::fs::File::open(path).map_err(|_| invalid())?;
        let mut bytes = Zeroizing::new(Vec::new());
        file.by_ref().take(CONFIG_BYTES + 1).read_to_end(&mut bytes).map_err(|_| invalid())?;
        if bytes.len() as u64 > CONFIG_BYTES {
            return Err(invalid());
        }
        let entries: BTreeMap<String, BTreeMap<String, Config>> =
            serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let mut targets = Vec::new();
        for (project, project_targets) in entries {
            if project.is_empty() || project_targets.len() > 10 {
                return Err(invalid());
            }
            for (id, entry) in project_targets {
                let secret = Zeroizing::new(entry.secret);
                let key = Zeroizing::new(
                    URL_SAFE_NO_PAD.decode(secret.as_bytes()).map_err(|_| invalid())?,
                );
                let url = webhook_transport::target(&entry.url).ok_or_else(invalid)?;
                if key.len() != 32 || !target_id(&id) || targets.len() >= 512 {
                    return Err(invalid());
                }
                targets.push(Target {
                    project: project.clone(),
                    id,
                    url_sha: digest(url.as_str().as_bytes()),
                    url,
                    key,
                });
            }
        }
        Ok(Self(targets))
    }

    pub async fn register<'a>(
        &self,
        db: &Database,
        grants: impl Iterator<Item = &'a Project>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let projects: BTreeSet<_> = grants.map(|grant| grant.project.as_str()).collect();
        if self.0.iter().any(|target| !projects.contains(target.project.as_str())) {
            return Err("A signing webhook names an unconfigured workspace".into());
        }
        let mut connection = db.get().await?;
        let tx = connection.transaction().await?;
        for project in projects {
            tx.execute(
                "UPDATE signing_cloud_webhook_targets SET enabled = false
                        WHERE project = $1 AND enabled",
                &[&project],
            )
            .await?;
        }
        for target in &self.0 {
            tx.execute(
                "INSERT INTO signing_cloud_webhook_targets (project, target_id, url_sha)
                 VALUES ($1,$2,$3) ON CONFLICT (project, target_id) DO UPDATE
                 SET url_sha = EXCLUDED.url_sha, enabled = true",
                &[&target.project, &target.id, &target.url_sha],
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn run(self, db: Database) {
        if self.0.is_empty() {
            return;
        }
        let targets = Arc::new(self.0);
        let projects: Vec<_> = targets.iter().map(|target| target.project.as_str()).collect();
        let ids: Vec<_> = targets.iter().map(|target| target.id.as_str()).collect();
        let digests: Vec<_> = targets.iter().map(|target| target.url_sha.as_str()).collect();
        let agent = webhook_transport::agent(Duration::from_secs(5));
        let mut jobs = JoinSet::new();
        let mut tick = tokio::time::interval(Duration::from_millis(350));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = jobs.join_next(), if !jobs.is_empty() => {}
                _ = tick.tick() => {
                    while jobs.len() < SLOTS {
                        let claimed = claim(&db, &projects, &ids, &digests).await;
                        let notice = match claimed {
                            Ok(Some(notice)) => notice,
                            Ok(None) => break,
                            Err(_) => {
                                eprintln!("PressJet Cloud: signing webhook outbox unavailable");
                                break;
                            }
                        };
                        let db = db.clone();
                        let agent = agent.clone();
                        let targets = targets.clone();
                        jobs.spawn(async move {
                            let index = notice.target;
                            let body = notice.body.clone();
                            let success = tokio::task::spawn_blocking(move || {
                                let target = &targets[index];
                                webhook_transport::send(&agent, &target.url, &target.key, body.as_bytes())
                            }).await.unwrap_or(false);
                            if settle(&db, notice, success).await.is_err() {
                                eprintln!("PressJet Cloud: could not record signing webhook delivery");
                            }
                        });
                    }
                }
            }
        }
    }
}

struct Notice {
    target: usize,
    cursor: i64,
    id: String,
    generation: i64,
    attempts: i32,
    body: String,
}

async fn claim(
    db: &Database,
    projects: &[&str],
    targets: &[&str],
    digests: &[&str],
) -> Result<Option<Notice>, Box<dyn std::error::Error>> {
    let row = db.get().await?.query_opt(
        "WITH candidate AS (
           SELECT delivery.event_cursor, delivery.target_id, configured.position
           FROM signing_cloud_webhook_deliveries delivery
           JOIN signing_cloud_webhook_targets active
             ON active.project = delivery.project AND active.target_id = delivery.target_id
             AND active.url_sha = delivery.url_sha AND active.enabled
           JOIN unnest($1::text[], $2::text[], $3::text[]) WITH ORDINALITY AS configured(project, target_id, url_sha, position)
             ON configured.project = delivery.project AND configured.target_id = delivery.target_id
             AND configured.url_sha = delivery.url_sha
           WHERE delivery.status = 'pending' AND delivery.next_at <= clock_timestamp()
           ORDER BY delivery.next_at, delivery.event_cursor
           FOR UPDATE OF delivery SKIP LOCKED LIMIT 1
         ), claimed AS (
           UPDATE signing_cloud_webhook_deliveries delivery
           SET status = CASE WHEN delivery.attempts >= $4 THEN 'failed' ELSE 'pending' END,
               attempts = least(delivery.attempts + 1, $4),
               generation = delivery.generation + 1,
               next_at = clock_timestamp() + interval '20 seconds'
           FROM candidate JOIN signing_cloud_events event ON event.cursor = candidate.event_cursor
           WHERE delivery.event_cursor = candidate.event_cursor AND delivery.target_id = candidate.target_id
           RETURNING candidate.position, event.cursor, delivery.target_id, delivery.generation, delivery.attempts,
             event.envelope_id, event.kind, to_char(event.occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
             delivery.status
         )
         SELECT * FROM claimed WHERE status = 'pending'",
        &[&projects, &targets, &digests, &MAX_ATTEMPTS],
    ).await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let position: i64 = row.get(0);
    let cursor: i64 = row.get(1);
    let envelope: &str = row.get(5);
    let kind: &str = row.get(6);
    Ok(Some(Notice {
        target: usize::try_from(position - 1)?,
        cursor,
        id: row.get(2),
        generation: row.get(3),
        attempts: row.get(4),
        body: json!({"type": format!("envelope.{kind}"), "id": cursor, "envelopeId": envelope,
            "occurredAt": row.get::<_, &str>(7), "url": format!("/cloud/v1/envelopes/{envelope}")})
        .to_string(),
    }))
}

async fn settle(
    db: &Database,
    notice: Notice,
    delivered: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let status = if delivered {
        "delivered"
    } else if notice.attempts >= MAX_ATTEMPTS {
        "failed"
    } else {
        "pending"
    };
    let delay = 2_i32.pow(notice.attempts.clamp(1, MAX_ATTEMPTS) as u32);
    db.get()
        .await?
        .execute(
            "UPDATE signing_cloud_webhook_deliveries
         SET status = $1, next_at = clock_timestamp() + make_interval(secs => $2::int),
             delivered_at = CASE WHEN $1 = 'delivered' THEN clock_timestamp() ELSE delivered_at END
         WHERE event_cursor = $3 AND target_id = $4 AND generation = $5 AND status = 'pending'",
            &[&status, &delay, &notice.cursor, &notice.id, &notice.generation],
        )
        .await?;
    Ok(())
}
