use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, billing, digest};
use super::{Failure, Result, actor, idempotency_key, read_body};

async fn admin<'a>(app: &'a App, headers: &HeaderMap) -> Result<&'a str> {
    let actor = actor(app, headers).await?;
    if !actor.organization_admin() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "organization_admin_required"));
    }
    Ok(billing::organization(actor.workspace))
}

pub async fn get(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let id = admin(&app, &headers).await?;
    let db = app.db.get().await?;
    let row = db.query_one(
        "SELECT display_name, version, stripe_customer_id IS NOT NULL FROM signing_cloud_organizations WHERE id = $1",
        &[&id],
    ).await?;
    let workspaces: Vec<String> = db
        .query(
            "SELECT id FROM signing_cloud_workspaces WHERE organization_id = $1 ORDER BY id",
            &[&id],
        )
        .await?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    let subscriptions: Vec<_> = db.query(
        "SELECT id, status, reconcile FROM signing_cloud_subscriptions WHERE organization_id = $1 ORDER BY id",
        &[&id],
    ).await?.into_iter().map(|row| json!({
        "id": row.get::<_, &str>(0), "status": row.get::<_, &str>(1), "needsReconciliation": row.get::<_, bool>(2),
    })).collect();
    Ok(Json(json!({"organizationId": id, "displayName": row.get::<_, &str>(0),
        "version": row.get::<_, i64>(1), "workspaces": workspaces, "subscriptions": subscriptions,
        "checkoutEnabled": row.get::<_, bool>(2) && app.billing.checkout_enabled(),
        "meteringEnabled": app.metering.as_ref().is_some_and(|publisher| publisher.enabled(id)),
        "plan": app.plans.summary(&db, id).await?})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Edit {
    display_name: String,
    version: i64,
}

pub async fn edit(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let id = admin(&app, request.headers()).await?;
    let (_, edit): (_, Edit) = read_body(&app, request).await?;
    let name = edit.display_name.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err(Failure::bad("invalid_organization_name"));
    }
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "UPDATE signing_cloud_organizations SET display_name = $1, version = version + 1
         WHERE id = $2 AND version = $3 RETURNING version",
            &[&name, &id, &edit.version],
        )
        .await?
        .ok_or_else(|| Failure::conflict("organization_changed"))?;
    Ok(Json(json!({"organizationId": id, "displayName": name, "version": row.get::<_, i64>(0)})))
}

#[derive(Deserialize)]
pub(super) struct Usage {
    after: Option<String>,
}

pub async fn usage(
    State(app): State<Arc<App>>,
    Query(query): Query<Usage>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let id = admin(&app, &headers).await?;
    let environment = app.metering.as_ref().map(|publisher| publisher.environment.as_str());
    let rows = app.db.get().await?.query(
        "SELECT u.envelope_id, u.workspace_id, u.document_count,
                to_char(u.occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
                CASE WHEN d.status IN ('pending','rejected') AND d.expires_at <= clock_timestamp()
                     THEN 'expired' ELSE d.status END,
                d.attempts, d.response_status,
                coalesce(d.status = 'rejected' AND d.environment = $3 AND d.expires_at > clock_timestamp(), false),
                to_char(d.accepted_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM signing_cloud_usage u LEFT JOIN signing_cloud_usage_deliveries d USING (envelope_id)
         WHERE u.organization_id = $1
           AND ($2::text IS NULL OR (u.occurred_at,u.envelope_id) >
                (SELECT occurred_at,envelope_id FROM signing_cloud_usage WHERE organization_id = $1 AND envelope_id = $2))
         ORDER BY u.occurred_at,u.envelope_id LIMIT 101",
        &[&id, &query.after, &environment],
    ).await?;
    let entries: Vec<_> = rows
        .iter()
        .take(100)
        .map(|row| {
            let mut entry = json!({
                "envelopeId": row.get::<_, &str>(0), "workspaceId": row.get::<_, &str>(1),
                "documentsSent": row.get::<_, i32>(2), "occurredAt": row.get::<_, &str>(3),
            });
            if let Some(status) = row.get::<_, Option<&str>>(4) {
                entry["metering"] = json!({
                    "status": status, "attempts": row.get::<_, i32>(5),
                    "httpStatus": row.get::<_, Option<i32>>(6), "retryable": row.get::<_, bool>(7),
                    "acceptedAt": row.get::<_, Option<&str>>(8),
                });
            }
            entry
        })
        .collect();
    let after = (rows.len() > 100).then(|| rows[99].get::<_, &str>(0));
    Ok(Json(json!({"organizationId": id, "entries": entries, "after": after})))
}

pub async fn retry_usage(
    State(app): State<Arc<App>>,
    Path(envelope): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let id = admin(&app, &headers).await?;
    let publisher = app
        .metering
        .as_ref()
        .ok_or_else(|| Failure::new(StatusCode::SERVICE_UNAVAILABLE, "metering_disabled"))?;
    let db = app.db.get().await?;
    let updated = db.execute(
        "UPDATE signing_cloud_usage_deliveries d SET status = 'pending', next_at = clock_timestamp()
         FROM signing_cloud_usage u WHERE d.envelope_id = $1 AND u.envelope_id = d.envelope_id
           AND u.organization_id = $2 AND d.environment = $3 AND d.status = 'rejected'
           AND d.expires_at > clock_timestamp()",
        &[&envelope, &id, &publisher.environment],
    ).await?;
    if updated == 0 {
        if db
            .query_opt(
                "SELECT 1 FROM signing_cloud_usage WHERE envelope_id = $1 AND organization_id = $2",
                &[&envelope, &id],
            )
            .await?
            .is_none()
        {
            return Err(Failure::missing());
        }
        return Err(Failure::conflict("usage_delivery_not_retryable"));
    }
    Ok(Json(json!({"status": "pending"})))
}

pub async fn checkout(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let id = admin(&app, &headers).await?;
    let intent = idempotency_key(&headers)?;
    if !app.billing.checkout_enabled() {
        return Err(Failure::new(StatusCode::SERVICE_UNAVAILABLE, "stripe_checkout_disabled"));
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_one(
        "SELECT stripe_customer_id, EXISTS(SELECT 1 FROM signing_cloud_subscriptions s WHERE s.organization_id = o.id
               AND (s.reconcile OR s.status NOT IN ('canceled','incomplete_expired')))
         FROM signing_cloud_organizations o WHERE o.id = $1 FOR UPDATE OF o",
        &[&id],
    ).await?;
    let customer: String =
        row.get::<_, Option<_>>(0).ok_or_else(|| Failure::conflict("stripe_customer_missing"))?;
    if row.get::<_, bool>(1) {
        return Err(Failure::conflict("stripe_subscription_exists"));
    }
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let live = app.billing.live;
    let expiry = now + 3600;
    let provider_key = digest(format!("{id}\0{intent}\0{expiry}").as_bytes());
    tx.execute(
        "INSERT INTO signing_cloud_checkout (organization_id, live, provider_key, expires_at)
         VALUES ($1,$2,$3,$4) ON CONFLICT (organization_id, live) DO UPDATE
         SET provider_key = EXCLUDED.provider_key, expires_at = EXCLUDED.expires_at, url = NULL
         WHERE signing_cloud_checkout.expires_at <= $5",
        &[&id, &live, &provider_key, &expiry, &now],
    )
    .await?;
    let existing = tx.query_one(
        "SELECT provider_key, expires_at, url FROM signing_cloud_checkout WHERE organization_id = $1 AND live = $2",
        &[&id, &live],
    ).await?;
    tx.commit().await?;
    drop(db);
    if let Some(url) = existing.get::<_, Option<String>>(2) {
        return Ok(Json(json!({"url": url})));
    }
    let provider_key: String = existing.get(0);
    let url = app
        .billing
        .create_checkout(customer, provider_key.clone(), existing.get(1))
        .await
        .map_err(|error| Failure::new(StatusCode::BAD_GATEWAY, error))?;
    app.db.get().await?.execute(
        "UPDATE signing_cloud_checkout SET url = $1 WHERE organization_id = $2 AND live = $3 AND provider_key = $4",
        &[&url, &id, &live, &provider_key],
    ).await?;
    Ok(Json(json!({"url": url})))
}

pub async fn webhook(State(app): State<Arc<App>>, request: Request) -> Result<StatusCode> {
    let signature = request
        .headers()
        .get("stripe-signature")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| Failure::bad("invalid_stripe_signature"))?
        .to_owned();
    let (raw, event): (_, Value) = read_body(&app, request).await?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    if !app.billing.authenticate(&signature, &raw, now) {
        return Err(Failure::bad("invalid_stripe_signature"));
    }
    let invalid = || Failure::bad("invalid_stripe_event");
    let id = event["id"].as_str().filter(|id| billing::resource(id, "evt_")).ok_or_else(invalid)?;
    let kind = event["type"].as_str().ok_or_else(invalid)?;
    let created = event["created"].as_i64().ok_or_else(invalid)?;
    if event["livemode"].as_bool() != Some(app.billing.live) {
        return Err(Failure::bad("stripe_mode_mismatch"));
    }
    let subscription = matches!(
        kind,
        "customer.subscription.created"
            | "customer.subscription.updated"
            | "customer.subscription.deleted"
            | "customer.subscription.paused"
            | "customer.subscription.resumed"
    );
    if !subscription
        && !matches!(
            kind,
            "invoice.paid"
                | "invoice.payment_failed"
                | "checkout.session.completed"
                | "checkout.session.async_payment_succeeded"
                | "charge.dispute.created"
                | "charge.refunded"
                | "radar.early_fraud_warning.created"
        )
    {
        return Ok(StatusCode::NO_CONTENT);
    }
    let object = &event["data"]["object"];
    let resource = object["id"].as_str().ok_or_else(invalid)?;
    let customer = object["customer"].as_str().or_else(|| object["customer"]["id"].as_str());
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let organization: Option<String> = if let Some(customer) = customer {
        tx.query_opt(
            "SELECT id FROM signing_cloud_organizations WHERE stripe_customer_id = $1",
            &[&customer],
        )
        .await?
        .map(|row| row.get(0))
    } else {
        None
    };
    let inserted = tx.execute(
        "INSERT INTO signing_cloud_stripe_events (id, organization_id, kind, created, resource_id)
         VALUES ($1,$2,$3,$4,$5) ON CONFLICT (id) DO NOTHING",
        &[&id, &organization, &kind, &created, &resource],
    ).await?;
    if inserted == 1
        && subscription
        && let Some(organization) = organization
    {
        let state = object["status"].as_str().ok_or_else(invalid)?;
        if !billing::resource(resource, "sub_") {
            return Err(invalid());
        }
        tx.execute(
            "INSERT INTO signing_cloud_subscriptions AS current (id, organization_id, status, event_created)
             VALUES ($1,$2,$3,$4) ON CONFLICT (id) DO UPDATE
             SET status = CASE WHEN EXCLUDED.event_created > current.event_created THEN EXCLUDED.status ELSE current.status END,
                 event_created = EXCLUDED.event_created,
                 reconcile = CASE WHEN EXCLUDED.event_created > current.event_created THEN false
                                  ELSE current.reconcile OR current.status <> EXCLUDED.status END
             WHERE EXCLUDED.organization_id = current.organization_id
               AND EXCLUDED.event_created >= current.event_created",
            &[&resource, &organization, &state, &created],
        ).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
