//! Durable publication of document usage to Metronome.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use deadpool_postgres::Transaction;
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use super::{Database, Project, billing, optional};
use crate::webhook_transport;

const FILE: &str = "PRESSJET_CLOUD_METRONOME_FILE";
const TOKEN: &str = "PRESSJET_CLOUD_METRONOME_TOKEN";
const MAX_CONFIG: u64 = 512 * 1024;
const EVENT: &str = "pressjet_documents_sent";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    environment: String,
    customers: BTreeMap<String, String>,
    test_ingest_url: Option<String>,
}

pub(super) struct Metering {
    pub environment: String,
    customers: BTreeMap<String, String>,
    token: Zeroizing<String>,
    endpoint: Url,
}

impl Metering {
    pub fn read<'a>(
        live: bool,
        grants: impl Iterator<Item = &'a Project>,
    ) -> Result<Option<Self>, String> {
        let (path, token) = match (optional(FILE)?, optional(TOKEN)?) {
            (None, None) => return Ok(None),
            (Some(path), Some(token)) => (path, Zeroizing::new(token)),
            _ => return Err(format!("Configure {FILE} and {TOKEN} together")),
        };
        let invalid = || format!("Invalid {FILE}");
        if token.is_empty()
            || token.len() > 4096
            || !token.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(format!("Invalid {TOKEN}"));
        }
        let file = std::fs::File::open(path).map_err(|_| invalid())?;
        let mut bytes = Vec::new();
        file.take(MAX_CONFIG + 1).read_to_end(&mut bytes).map_err(|_| invalid())?;
        if bytes.len() as u64 > MAX_CONFIG {
            return Err(invalid());
        }
        let input: Config = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let organizations: BTreeSet<_> = grants.map(billing::organization).collect();
        let mut assigned = BTreeSet::new();
        let mut customers = input.customers;
        for (id, customer) in &mut customers {
            customer.make_ascii_lowercase();
            if !organizations.contains(id.as_str())
                || !customer_id(customer)
                || !assigned.insert(customer.clone())
            {
                return Err(format!(
                    "{FILE} must map each configured organization to a distinct Metronome Customer UUID"
                ));
            }
        }
        if input.environment.is_empty()
            || input.environment.len() > 64
            || !input
                .environment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        {
            return Err(format!("{FILE} needs a stable environment ID"));
        }
        let (endpoint, mode) = if let Some(raw) = &input.test_ingest_url {
            let url = webhook_transport::target(raw)
                .filter(|url| {
                    !live
                        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
                        && url.path() == "/v1/ingest"
                        && url.query().is_none()
                        && url.port() != Some(0)
                })
                .ok_or_else(|| {
                    format!("{FILE} testIngestUrl must be a loopback /v1/ingest URL in test mode")
                })?;
            (url, "fixture")
        } else {
            (
                Url::parse("https://api.metronome.com/v1/ingest").expect("valid Metronome API URL"),
                if live { "live" } else { "sandbox" },
            )
        };
        Ok(Some(Self {
            environment: format!("{mode}:{}", input.environment),
            customers,
            token,
            endpoint,
        }))
    }

    pub fn enabled(&self, organization: &str) -> bool {
        self.customers.contains_key(organization)
    }

    pub async fn enqueue(
        &self,
        tx: &Transaction<'_>,
        envelope: &str,
        organization: &str,
    ) -> Result<(), tokio_postgres::Error> {
        if let Some(customer) = self.customers.get(organization) {
            tx.execute(
                "INSERT INTO signing_cloud_usage_deliveries (envelope_id, environment, customer_id, expires_at)
                 SELECT envelope_id, $2, $3, occurred_at + interval '33 days'
                 FROM signing_cloud_usage WHERE envelope_id = $1 AND organization_id = $4",
                &[&envelope, &self.environment, &customer, &organization],
            ).await?;
        }
        Ok(())
    }

    pub async fn run(self: Arc<Self>, db: Database) {
        let agent = webhook_transport::agent(Duration::from_secs(10));
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            if self.publish_batch(&db, &agent).await.is_err() {
                eprintln!("PressJet Cloud: could not process the usage outbox");
            }
        }
    }

    async fn publish_batch(
        self: &Arc<Self>,
        db: &Database,
        agent: &ureq::Agent,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let deliveries = claim(db, &self.environment).await?;
        if deliveries.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = deliveries.iter().map(|row| row.envelope.clone()).collect();
        let attempts: Vec<_> = deliveries.iter().map(|row| row.attempts).collect();
        let agent = agent.clone();
        let publisher = self.clone();
        let outcome = tokio::task::spawn_blocking(move || publisher.publish(&agent, deliveries))
            .await
            .unwrap_or(Outcome::Retry(None));
        let (status, code) = match outcome {
            Outcome::Accepted => ("accepted", Some(200)),
            Outcome::Retry(code) => ("pending", code),
            Outcome::Rejected(code) => {
                eprintln!("PressJet Cloud: Metronome rejected a usage batch (HTTP {code})");
                ("rejected", Some(code))
            }
        };
        db.get().await?.execute(
            "UPDATE signing_cloud_usage_deliveries d
             SET status = $3, response_status = $4,
                 accepted_at = CASE WHEN $3 = 'accepted' THEN clock_timestamp() END,
                 next_at = clock_timestamp() + make_interval(secs => least(900, 1 << least(d.attempts, 10)))
             FROM unnest($1::text[], $2::int[]) item(envelope_id, attempts)
             WHERE d.envelope_id = item.envelope_id AND d.attempts = item.attempts AND d.status = 'pending'",
            &[&ids, &attempts, &status, &code],
        ).await?;
        Ok(())
    }

    fn publish(&self, agent: &ureq::Agent, deliveries: Vec<Delivery>) -> Outcome {
        let events: Vec<_> = deliveries.into_iter().map(|item| item.event).collect();
        let body = serde_json::to_vec(&events).expect("usage event values serialize");
        let response = agent
            .post(self.endpoint.as_str())
            .header("Authorization", format!("Bearer {}", self.token.as_str()))
            .header("Content-Type", "application/json")
            .send(body.as_slice());
        let code = match response {
            Ok(response) => response.status().as_u16(),
            Err(ureq::Error::StatusCode(code)) => code,
            Err(_) => return Outcome::Retry(None),
        };
        match code {
            200 => Outcome::Accepted,
            400..=499 if code != 429 => Outcome::Rejected(code.into()),
            _ => Outcome::Retry(Some(code.into())),
        }
    }
}

fn customer_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, byte)| {
            if matches!(i, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() }
        })
}

enum Outcome {
    Accepted,
    Retry(Option<i32>),
    Rejected(i32),
}

#[derive(Serialize)]
struct Event {
    transaction_id: String,
    customer_id: String,
    timestamp: String,
    event_type: &'static str,
    properties: Documents,
}

#[derive(Serialize)]
struct Documents {
    document_count: String,
}

struct Delivery {
    envelope: String,
    attempts: i32,
    event: Event,
}

async fn claim(
    db: &Database,
    environment: &str,
) -> Result<Vec<Delivery>, Box<dyn std::error::Error>> {
    let connection = db.get().await?;
    connection
        .execute(
            "UPDATE signing_cloud_usage_deliveries SET status = 'expired'
         WHERE environment = $1 AND status = 'pending'
           AND next_at <= clock_timestamp() AND expires_at <= clock_timestamp()",
            &[&environment],
        )
        .await?;
    let rows = connection
        .query(
            "WITH due AS MATERIALIZED (
             SELECT customer_id FROM signing_cloud_usage_deliveries
             WHERE environment = $1 AND status = 'pending'
               AND next_at <= clock_timestamp() AND expires_at > clock_timestamp()
             ORDER BY next_at, envelope_id LIMIT 1
         ), batch AS (
             SELECT d.envelope_id FROM signing_cloud_usage_deliveries d
             JOIN due USING (customer_id)
             WHERE d.environment = $1 AND d.status = 'pending'
               AND d.next_at <= clock_timestamp() AND d.expires_at > clock_timestamp()
             ORDER BY d.next_at, d.envelope_id LIMIT 100 FOR UPDATE OF d SKIP LOCKED
         )
         UPDATE signing_cloud_usage_deliveries d
         SET next_at = clock_timestamp() + interval '30 seconds', attempts = d.attempts + 1
         FROM batch JOIN signing_cloud_usage u USING (envelope_id)
         WHERE d.envelope_id = batch.envelope_id
         RETURNING d.envelope_id, d.attempts, d.customer_id, u.document_count,
             to_char(u.occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
            &[&environment],
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let envelope: String = row.get(0);
            Delivery {
                event: Event {
                    transaction_id: format!("pressjet-envelope-{envelope}"),
                    customer_id: row.get(2),
                    timestamp: row.get(4),
                    event_type: EVENT,
                    properties: Documents { document_count: row.get::<_, i32>(3).to_string() },
                },
                envelope,
                attempts: row.get(1),
            }
        })
        .collect())
}
