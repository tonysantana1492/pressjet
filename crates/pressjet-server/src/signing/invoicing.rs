//! PressJet rates its own usage. Stripe receives a fixed subtotal as a draft invoice.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::time::Duration;

use deadpool_postgres::Transaction;
use serde::Deserialize;
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

use super::{Project, billing, optional};

const RATE_FILE: &str = "PRESSJET_CLOUD_USAGE_RATES_FILE";
const KEY: &str = "PRESSJET_CLOUD_STRIPE_INVOICING_KEY";
const TEST_URL: &str = "PRESSJET_CLOUD_STRIPE_INVOICING_TEST_URL";
const API_VERSION: &str = "2026-11-18.endive";
const MAX_CONFIG: u64 = 512 * 1024;

#[derive(Default)]
pub(super) struct UsageBilling {
    rates: BTreeMap<String, Rate>,
    pub stripe: Option<Stripe>,
    pub live: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rate {
    unit_amount: i64,
    currency: String,
}

impl UsageBilling {
    pub fn read<'a>(live: bool, grants: impl Iterator<Item = &'a Project>) -> Result<Self, String> {
        let mut rates = BTreeMap::<String, Rate>::new();
        if let Some(path) = optional(RATE_FILE)? {
            let invalid = || format!("Invalid {RATE_FILE}");
            let file = std::fs::File::open(path).map_err(|_| invalid())?;
            let mut bytes = Vec::new();
            file.take(MAX_CONFIG + 1).read_to_end(&mut bytes).map_err(|_| invalid())?;
            if bytes.len() as u64 > MAX_CONFIG {
                return Err(invalid());
            }
            rates = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            let organizations: BTreeSet<_> = grants.map(billing::organization).collect();
            if rates.iter().any(|(org, rate)| {
                !organizations.contains(org.as_str())
                    || rate.currency.len() != 3
                    || !rate.currency.bytes().all(|byte| byte.is_ascii_lowercase())
                    || !(1..=99_999_999).contains(&rate.unit_amount)
            }) {
                return Err(invalid());
            }
        }
        let stripe = Stripe::read(live)?;
        Ok(Self { rates, stripe, live })
    }

    pub fn scope(&self) -> &'static str {
        if self.stripe.as_ref().is_some_and(|stripe| stripe.fixture) {
            "fixture"
        } else if self.live {
            "live"
        } else {
            "test"
        }
    }

    pub fn has_rate(&self, organization: &str) -> bool {
        self.rates.contains_key(organization)
    }

    pub async fn rate_send(
        &self,
        tx: &Transaction<'_>,
        envelope: &str,
        organization: &str,
    ) -> Result<(), tokio_postgres::Error> {
        let Some(rate) = self.rates.get(organization) else { return Ok(()) };
        let month: String = tx
            .query_one(
                "SELECT to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM')
             FROM signing_cloud_usage WHERE envelope_id = $1 AND organization_id = $2",
                &[&envelope, &organization],
            )
            .await?
            .get(0);
        tx.execute(
            "INSERT INTO signing_cloud_usage_rates (organization_id, month, currency, unit_amount)
             VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
            &[&organization, &month, &rate.currency, &rate.unit_amount],
        )
        .await?;
        tx.execute(
            "INSERT INTO signing_cloud_rated_usage (envelope_id, organization_id, month) VALUES ($1,$2,$3)",
            &[&envelope, &organization, &month],
        ).await?;
        Ok(())
    }
}

pub(super) async fn lock_usage(
    tx: &Transaction<'_>,
    organization: &str,
) -> Result<(), tokio_postgres::Error> {
    tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1, 4170284))", &[&organization])
        .await?;
    Ok(())
}

pub(super) struct Stripe {
    key: Zeroizing<String>,
    base: Url,
    live: bool,
    fixture: bool,
}

impl Stripe {
    fn read(live: bool) -> Result<Option<Self>, String> {
        let key = optional(KEY)?.map(Zeroizing::new);
        let test_url = optional(TEST_URL)?;
        let Some(key) = key else {
            return if test_url.is_none() {
                Ok(None)
            } else {
                Err(format!("{TEST_URL} requires {KEY}"))
            };
        };
        let prefixes = if live { ["rk_live_", "sk_live_"] } else { ["rk_test_", "sk_test_"] };
        if !prefixes.iter().any(|prefix| key.starts_with(prefix))
            || key.len() > 4096
            || !key.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(format!("Invalid {KEY} for the configured Stripe mode"));
        }
        let fixture = test_url.is_some();
        let base = if let Some(raw) = test_url {
            crate::webhook_transport::target(&raw)
                .filter(|url| {
                    !live
                        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
                        && url.path() == "/"
                        && url.query().is_none()
                        && url.port() != Some(0)
                })
                .ok_or_else(|| format!("{TEST_URL} requires a loopback origin in test mode"))?
        } else {
            Url::parse("https://api.stripe.com/").expect("constant Stripe API URL")
        };
        Ok(Some(Self { key, base, live, fixture }))
    }

    pub async fn draft(
        &self,
        customer: &str,
        operation: &str,
        month: &str,
        currency: &str,
    ) -> Result<String, &'static str> {
        let label = format!("PressJet Cloud document usage for {month}");
        let response = self
            .post(
                "v1/invoices",
                &format!("pj-usage-{operation}-draft"),
                &[
                    ("customer", customer),
                    ("currency", currency),
                    ("auto_advance", "false"),
                    ("pending_invoice_items_behavior", "exclude"),
                    ("description", &label),
                    ("metadata[pressjet_usage]", operation),
                ],
            )
            .await?;
        if response["customer"] != customer
            || response["currency"] != currency
            || response["status"] != "draft"
            || response["auto_advance"] != false
            || response["livemode"] != self.live
            || response["metadata"]["pressjet_usage"] != operation
        {
            return Err("stripe_usage_invoice_mismatch");
        }
        id(&response, "in_")
    }

    pub async fn item(&self, line: &InvoiceLine<'_>) -> Result<String, &'static str> {
        let label = format!("{} documents sent in {}", line.documents, line.month);
        let amount = line.amount.to_string();
        let response = self
            .post(
                "v1/invoiceitems",
                &format!("pj-usage-{}-item", line.operation),
                &[
                    ("customer", line.customer),
                    ("invoice", line.invoice),
                    ("amount", &amount),
                    ("currency", line.currency),
                    ("description", &label),
                    ("metadata[pressjet_usage]", line.operation),
                ],
            )
            .await?;
        if response["customer"] != line.customer
            || response["invoice"] != line.invoice
            || response["amount"] != line.amount
            || response["currency"] != line.currency
            || response["livemode"] != self.live
            || response["metadata"]["pressjet_usage"] != line.operation
        {
            return Err("stripe_usage_invoice_mismatch");
        }
        id(&response, "ii_")
    }

    async fn post(
        &self,
        path: &str,
        idempotency: &str,
        pairs: &[(&str, &str)],
    ) -> Result<Value, &'static str> {
        let key = self.key.clone();
        let endpoint = self.base.join(path).expect("constant relative Stripe path");
        let idempotency = idempotency.to_owned();
        let form =
            url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
        tokio::task::spawn_blocking(move || {
            let mut response = crate::webhook_transport::agent(Duration::from_secs(10))
                .post(endpoint.as_str())
                .header("Authorization", format!("Bearer {}", key.as_str()))
                .header("Idempotency-Key", idempotency)
                .header("Stripe-Version", API_VERSION)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .send(form.as_bytes())
                .map_err(|_| "stripe_usage_invoice_failed")?;
            let data = response
                .body_mut()
                .with_config()
                .limit(512 * 1024)
                .read_to_vec()
                .map_err(|_| "stripe_usage_invoice_failed")?;
            serde_json::from_slice(&data).map_err(|_| "stripe_usage_invoice_failed")
        })
        .await
        .map_err(|_| "stripe_usage_invoice_failed")?
    }
}

fn id(value: &Value, prefix: &str) -> Result<String, &'static str> {
    value["id"]
        .as_str()
        .filter(|value| billing::resource(value, prefix))
        .map(str::to_owned)
        .ok_or("stripe_usage_invoice_mismatch")
}

pub(super) struct InvoiceLine<'a> {
    pub customer: &'a str,
    pub invoice: &'a str,
    pub operation: &'a str,
    pub month: &'a str,
    pub currency: &'a str,
    pub documents: i64,
    pub amount: i64,
}
