//! Preview and export monthly usage calculated from PressJet's own ledger.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use deadpool_postgres::GenericClient;
use serde_json::{Value, json};
use tokio_postgres::Row;

use super::super::{App, invoicing, new_id};
use super::{Failure, Result, cloud_billing};

fn month_param(month: &str) -> Result<&str> {
    let bytes = month.as_bytes();
    if bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && &month[..4] != "0000"
        && month[5..].parse::<u8>().is_ok_and(|value| (1..=12).contains(&value))
        && bytes[5..].iter().all(u8::is_ascii_digit)
    {
        return Ok(month);
    }
    Err(Failure::bad("invalid_usage_month"))
}

async fn totals(db: &impl GenericClient, organization: &str, month: &str) -> Result<Value> {
    let row = db.query_one(
        "SELECT count(r.envelope_id), coalesce(sum(u.document_count),0), rate.currency, rate.unit_amount,
                $2 < to_char(statement_timestamp() AT TIME ZONE 'UTC', 'YYYY-MM')
         FROM (SELECT $1::text AS org, $2::text AS month) period
         LEFT JOIN signing_cloud_usage_rates rate ON rate.organization_id = period.org AND rate.month = period.month
         LEFT JOIN signing_cloud_rated_usage r ON r.organization_id = rate.organization_id AND r.month = rate.month
         LEFT JOIN signing_cloud_usage u ON u.envelope_id = r.envelope_id
         GROUP BY rate.currency, rate.unit_amount",
        &[&organization, &month],
    ).await?;
    let documents: i64 = row.get(1);
    let price: Option<i64> = row.get(3);
    let amount = documents
        .checked_mul(price.unwrap_or(0))
        .ok_or_else(|| Failure::conflict("usage_amount_too_large"))?;
    Ok(json!({
        "month": month, "closed": row.get::<_, bool>(4), "envelopes": row.get::<_, i64>(0),
        "documents": documents, "currency": row.get::<_, Option<&str>>(2),
        "unitAmount": price, "amount": amount,
    }))
}

async fn status(
    db: &impl GenericClient,
    organization: &str,
    month: &str,
    scope: &str,
) -> Result<Option<Row>> {
    Ok(db.query_opt(
        "SELECT operation_id, customer_id, documents, amount, currency, stripe_invoice_id, stripe_item_id,
                coalesce(draft_attempt_at < clock_timestamp() - interval '23 hours' AND stripe_invoice_id IS NULL, false)
                OR coalesce(item_attempt_at < clock_timestamp() - interval '23 hours' AND stripe_item_id IS NULL, false)
         FROM signing_cloud_usage_invoices WHERE organization_id = $1 AND month = $2 AND scope = $3",
        &[&organization, &month, &scope],
    ).await?)
}

fn view(row: &Row) -> Value {
    let item = row.get::<_, Option<&str>>(6);
    let state = if item.is_some() {
        "draft"
    } else if row.get::<_, bool>(7) {
        "reconciliation_required"
    } else {
        "pending"
    };
    json!({
        "state": state, "operationId": row.get::<_, &str>(0), "documents": row.get::<_, i64>(2),
        "amount": row.get::<_, i64>(3), "currency": row.get::<_, &str>(4),
        "stripeInvoiceId": row.get::<_, Option<&str>>(5),
    })
}

pub(super) async fn preview(
    State(app): State<Arc<App>>,
    Path(month): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let organization = &cloud_billing::admin(&app, &headers).await?;
    let month = month_param(&month)?;
    let db = app.db.get().await?;
    let mut preview = totals(&db, organization, month).await?;
    preview["invoice"] =
        json!(status(&db, organization, month, app.invoicing.scope()).await?.as_ref().map(view));
    Ok(Json(preview))
}

async fn reserve(app: &App, organization: &str, month: &str, scope: &str) -> Result<Row> {
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    invoicing::lock_usage(&tx, organization).await?;
    if let Some(saved) = status(&tx, organization, month, scope).await? {
        return Ok(saved);
    }
    let total = totals(&tx, organization, month).await?;
    if total["closed"] != true {
        return Err(Failure::conflict("usage_month_open"));
    }
    let documents = total["documents"]
        .as_i64()
        .filter(|value| *value > 0)
        .ok_or_else(|| Failure::conflict("no_billable_usage"))?;
    let amount = total["amount"]
        .as_i64()
        .filter(|value| (1..=99_999_999).contains(value))
        .ok_or_else(|| Failure::conflict("usage_amount_too_large"))?;
    let currency = total["currency"].as_str().ok_or_else(Failure::internal)?;
    let customer = tx
        .query_one(
            "SELECT stripe_customer_id FROM signing_cloud_organizations WHERE id = $1",
            &[&organization],
        )
        .await?
        .get::<_, Option<String>>(0)
        .ok_or_else(|| Failure::conflict("stripe_customer_missing"))?;
    tx.execute(
        "INSERT INTO signing_cloud_usage_invoices
            (organization_id, month, scope, operation_id, customer_id, documents, amount, currency)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
        &[&organization, &month, &scope, &new_id()?, &customer, &documents, &amount, &currency],
    )
    .await?;
    let saved = status(&tx, organization, month, scope).await?.ok_or_else(Failure::internal)?;
    tx.commit().await?;
    Ok(saved)
}

pub(super) async fn draft(
    State(app): State<Arc<App>>,
    Path(month): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let organization = &cloud_billing::admin(&app, &headers).await?;
    let month = month_param(&month)?;
    let stripe = app.invoicing.stripe.as_ref().ok_or_else(|| {
        Failure::new(StatusCode::SERVICE_UNAVAILABLE, "stripe_usage_invoicing_disabled")
    })?;
    let scope = app.invoicing.scope();
    let row = reserve(&app, organization, month, scope).await?;
    if row.get::<_, Option<&str>>(6).is_some() {
        return Ok(Json(view(&row)));
    }
    let reconcile = || Failure::conflict("stripe_usage_reconciliation_required");
    let remote = |code| Failure::new(StatusCode::BAD_GATEWAY, code);
    let operation: &str = row.get(0);
    let customer: &str = row.get(1);
    let currency: &str = row.get(4);
    let invoice = if let Some(id) = row.get::<_, Option<String>>(5) {
        id
    } else {
        let allowed: bool = app.db.get().await?.query_one(
            "UPDATE signing_cloud_usage_invoices SET draft_attempt_at = coalesce(draft_attempt_at, clock_timestamp())
             WHERE organization_id = $1 AND month = $2 AND scope = $3
             RETURNING draft_attempt_at >= clock_timestamp() - interval '23 hours'",
            &[&organization, &month, &scope],
        ).await?.get(0);
        if !allowed {
            return Err(reconcile());
        }
        let invoice = stripe.draft(customer, operation, month, currency).await.map_err(remote)?;
        let changed = app
            .db
            .get()
            .await?
            .execute(
                "UPDATE signing_cloud_usage_invoices SET stripe_invoice_id = $4
             WHERE organization_id = $1 AND month = $2 AND scope = $3
               AND (stripe_invoice_id IS NULL OR stripe_invoice_id = $4)",
                &[&organization, &month, &scope, &invoice],
            )
            .await?;
        if changed != 1 {
            return Err(reconcile());
        }
        invoice
    };
    let allowed: bool = app.db.get().await?.query_one(
        "UPDATE signing_cloud_usage_invoices SET item_attempt_at = coalesce(item_attempt_at, clock_timestamp())
         WHERE organization_id = $1 AND month = $2 AND scope = $3
         RETURNING item_attempt_at >= clock_timestamp() - interval '23 hours'",
        &[&organization, &month, &scope],
    ).await?.get(0);
    if !allowed {
        return Err(reconcile());
    }
    let item = stripe
        .item(&invoicing::InvoiceLine {
            customer,
            invoice: &invoice,
            operation,
            month,
            currency,
            documents: row.get(2),
            amount: row.get(3),
        })
        .await
        .map_err(remote)?;
    let db = app.db.get().await?;
    let changed = db
        .execute(
            "UPDATE signing_cloud_usage_invoices SET stripe_item_id = $4
         WHERE organization_id = $1 AND month = $2 AND scope = $3
           AND (stripe_item_id IS NULL OR stripe_item_id = $4)",
            &[&organization, &month, &scope, &item],
        )
        .await?;
    if changed != 1 {
        return Err(reconcile());
    }
    let completed = status(&db, organization, month, scope).await?.ok_or_else(Failure::internal)?;
    Ok(Json(view(&completed)))
}
