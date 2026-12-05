use std::env;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use serde_json::Value;
use sha2::Sha256;
use url::Url;
use zeroize::Zeroizing;

use super::{Database, Project};

#[derive(Default)]
pub(super) struct Billing {
    webhook_secret: Option<Zeroizing<String>>,
    checkout: Option<Checkout>,
    pub live: bool,
}

struct Checkout {
    key: Zeroizing<String>,
    price: String,
    return_url: String,
}

impl Billing {
    pub fn from_environment() -> Result<Self, String> {
        let live = match env::var("PRESSJET_CLOUD_STRIPE_MODE").as_deref() {
            Ok("live") => true,
            Ok("test") | Err(_) => false,
            Ok(_) => return Err("PRESSJET_CLOUD_STRIPE_MODE must be test or live".into()),
        };
        let webhook_secret = env::var("PRESSJET_CLOUD_STRIPE_WEBHOOK_SECRET")
            .ok()
            .filter(|key| !key.is_empty())
            .map(Zeroizing::new);
        if webhook_secret.as_ref().is_some_and(|key| !key.starts_with("whsec_")) {
            return Err("Invalid PRESSJET_CLOUD_STRIPE_WEBHOOK_SECRET".into());
        }
        let checkout = if let Ok(key) = env::var("PRESSJET_CLOUD_STRIPE_KEY") {
            let prefix = if live { ["rk_live_", "sk_live_"] } else { ["rk_test_", "sk_test_"] };
            if !prefix.iter().any(|prefix| key.starts_with(prefix)) || webhook_secret.is_none() {
                return Err(
                    "Stripe checkout requires a key for the configured mode and a webhook secret"
                        .into(),
                );
            }
            let price = env::var("PRESSJET_CLOUD_STRIPE_PRICE_ID")
                .map_err(|_| "Missing PRESSJET_CLOUD_STRIPE_PRICE_ID")?;
            if !resource(&price, "price_") {
                return Err("Invalid PRESSJET_CLOUD_STRIPE_PRICE_ID".into());
            }
            let raw = env::var("PRESSJET_CLOUD_STRIPE_RETURN_URL")
                .map_err(|_| "Missing PRESSJET_CLOUD_STRIPE_RETURN_URL")?;
            let url = Url::parse(&raw).map_err(|_| "Invalid PRESSJET_CLOUD_STRIPE_RETURN_URL")?;
            if url.scheme() != "https"
                || url.host().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err("Use an HTTPS PRESSJET_CLOUD_STRIPE_RETURN_URL".into());
            }
            Some(Checkout { key: Zeroizing::new(key), price, return_url: url.into() })
        } else {
            None
        };
        Ok(Self { webhook_secret, checkout, live })
    }

    pub fn checkout_enabled(&self) -> bool {
        self.checkout.is_some()
    }

    pub async fn create_checkout(
        &self,
        customer: String,
        intent: String,
        expires_at: i64,
    ) -> Result<String, &'static str> {
        let checkout = self.checkout.as_ref().ok_or("stripe_checkout_disabled")?;
        let key = checkout.key.clone();
        let expires_at = expires_at.to_string();
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("mode", "subscription"),
                ("customer", customer.as_str()),
                ("line_items[0][price]", checkout.price.as_str()),
                ("line_items[0][quantity]", "1"),
                ("success_url", checkout.return_url.as_str()),
                ("cancel_url", checkout.return_url.as_str()),
                ("expires_at", expires_at.as_str()),
                ("integration_identifier", "pressjet-cloud-vfhjtqmx"),
            ])
            .finish();
        tokio::task::spawn_blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(10)))
                .max_redirects(0)
                .build()
                .into();
            let mut response = agent
                .post("https://api.stripe.com/v1/checkout/sessions")
                .header("Authorization", format!("Bearer {}", key.as_str()))
                .header("Idempotency-Key", intent)
                .header("Stripe-Version", "2026-11-18.endive")
                .header("Content-Type", "application/x-www-form-urlencoded")
                .send(body.as_bytes())
                .map_err(|_| "stripe_checkout_failed")?;
            let text = response
                .body_mut()
                .with_config()
                .limit(512 * 1024)
                .read_to_string()
                .map_err(|_| "stripe_checkout_failed")?;
            let value: Value = serde_json::from_str(&text).map_err(|_| "stripe_checkout_failed")?;
            let raw = value["url"].as_str().ok_or("stripe_checkout_failed")?;
            let url = Url::parse(raw).map_err(|_| "stripe_checkout_failed")?;
            if url.scheme() != "https"
                || url.host_str() != Some("checkout.stripe.com")
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err("stripe_checkout_failed");
            }
            Ok(raw.to_owned())
        })
        .await
        .map_err(|_| "stripe_checkout_failed")?
    }

    pub fn authenticate(&self, header: &str, body: &[u8], now: i64) -> bool {
        let Some(secret) = &self.webhook_secret else {
            return false;
        };
        let mut timestamp = None;
        let mut signatures = Vec::new();
        for piece in header.split(',') {
            match piece.split_once('=') {
                Some(("t", value)) if timestamp.is_none() => timestamp = value.parse::<i64>().ok(),
                Some(("t", _)) => return false,
                Some(("v1", value)) => signatures.push(value),
                _ => {}
            }
        }
        let Some(timestamp) = timestamp else {
            return false;
        };
        if timestamp.abs_diff(now) > 300 {
            return false;
        }
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC key length");
        mac.update(format!("{timestamp}.").as_bytes());
        mac.update(body);
        let expected: String =
            mac.finalize().into_bytes().iter().map(|value| format!("{value:02x}")).collect();
        signatures
            .iter()
            .any(|signature| crate::server::same_bytes(signature.as_bytes(), expected.as_bytes()))
    }
}

pub(super) fn organization(grant: &Project) -> &str {
    grant.organization.as_deref().unwrap_or(&grant.project)
}

pub(super) fn resource(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|rest| {
        !rest.is_empty()
            && rest.len() <= 128
            && rest.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

pub(super) async fn register_workspaces<'a>(
    db: &Database,
    grants: impl Iterator<Item = &'a Project>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut db = db.get().await?;
    let tx = db.transaction().await?;
    let mut grants: Vec<_> = grants.collect();
    grants.sort_by(|a, b| organization(a).cmp(organization(b)).then(a.project.cmp(&b.project)));
    for grant in grants {
        let id = organization(grant);
        if id.is_empty()
            || id.len() > 128
            || grant.stripe_customer_id.as_deref().is_some_and(|id| !resource(id, "cus_"))
        {
            return Err("Invalid signing organization or Stripe Customer ID".into());
        }
        tx.execute(
            "INSERT INTO signing_cloud_organizations (id, display_name) VALUES ($1,$1) ON CONFLICT DO NOTHING",
            &[&id],
        ).await?;
        if let Some(customer) = &grant.stripe_customer_id {
            let count = tx
                .execute(
                    "UPDATE signing_cloud_organizations SET stripe_customer_id = $2
                 WHERE id = $1 AND (stripe_customer_id IS NULL OR stripe_customer_id = $2)",
                    &[&id, &customer],
                )
                .await?;
            if count != 1 {
                return Err("A signing organization has conflicting Stripe Customer IDs".into());
            }
        }
        tx.execute(
            "INSERT INTO signing_cloud_workspaces (id, organization_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            &[&grant.project, &id],
        ).await?;
        let current: String = tx
            .query_one(
                "SELECT organization_id FROM signing_cloud_workspaces WHERE id = $1",
                &[&grant.project],
            )
            .await?
            .get(0);
        if current != id {
            return Err("A signing workspace is already assigned to another organization".into());
        }
    }
    tx.commit().await?;
    Ok(())
}
