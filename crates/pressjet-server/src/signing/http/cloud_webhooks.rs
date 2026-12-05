use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, webhooks};
use super::{Failure, Result, project};

#[derive(Deserialize)]
pub(super) struct Page {
    after: Option<String>,
}

pub async fn deliveries(
    State(app): State<Arc<App>>,
    Path(envelope): Path<String>,
    Query(page): Query<Page>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let sender = project(&app, &headers).await?;
    let (after, target) = if let Some(after) = page.after.as_deref() {
        let (event, target) =
            after.split_once(':').ok_or_else(|| Failure::bad("invalid_cursor"))?;
        let event = event.parse::<i64>().map_err(|_| Failure::bad("invalid_cursor"))?;
        if event <= 0 || !webhooks::target_id(target) {
            return Err(Failure::bad("invalid_cursor"));
        }
        (event, target)
    } else {
        (0, "")
    };
    let db = app.db.get().await?;
    db.query_opt(
        "SELECT id FROM signing_envelopes WHERE project = $1 AND id = $2 AND review_sha IS NOT NULL",
        &[&sender.project, &envelope],
    ).await?.ok_or_else(Failure::missing)?;
    let rows = db
        .query(
            "SELECT d.event_cursor, e.kind, d.target_id, d.status, d.attempts,
                t.enabled AND t.url_sha = d.url_sha,
                to_char(d.delivered_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM signing_cloud_webhook_deliveries d
         JOIN signing_cloud_events e ON e.cursor = d.event_cursor
         JOIN signing_cloud_webhook_targets t ON t.project = d.project AND t.target_id = d.target_id
         WHERE d.project = $1 AND e.envelope_id = $2 AND (d.event_cursor,d.target_id) > ($3,$4)
         ORDER BY d.event_cursor,d.target_id LIMIT 101",
            &[&sender.project, &envelope, &after, &target],
        )
        .await?;
    let after = (rows.len() > 100)
        .then(|| format!("{}:{}", rows[99].get::<_, i64>(0), rows[99].get::<_, &str>(2)));
    let deliveries: Vec<_> = rows.iter().take(100).map(|row| json!({
        "eventId": row.get::<_, i64>(0), "type": format!("envelope.{}", row.get::<_, &str>(1)),
        "targetId": row.get::<_, &str>(2), "status": row.get::<_, &str>(3),
        "attempts": row.get::<_, i32>(4), "targetEnabled": row.get::<_, bool>(5),
        "deliveredAt": row.get::<_, Option<&str>>(6),
    })).collect();
    Ok(Json(json!({"deliveries": deliveries, "after": after})))
}

pub async fn retry(
    State(app): State<Arc<App>>,
    Path((envelope, event, target)): Path<(String, i64, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let sender = project(&app, &headers).await?;
    let db = app.db.get().await?;
    let changed = db
        .execute(
            "UPDATE signing_cloud_webhook_deliveries d
         SET status = 'pending', attempts = 0, next_at = clock_timestamp()
         FROM signing_cloud_events e, signing_cloud_webhook_targets t
         WHERE d.project = $1 AND e.envelope_id = $2 AND d.event_cursor = $3 AND d.target_id = $4
           AND e.cursor = d.event_cursor AND t.project = d.project AND t.target_id = d.target_id
           AND t.enabled AND t.url_sha = d.url_sha AND d.status = 'failed'",
            &[&sender.project, &envelope, &event, &target],
        )
        .await?;
    if changed == 0 {
        db.query_opt(
            "SELECT 1 FROM signing_cloud_webhook_deliveries d JOIN signing_cloud_events e ON e.cursor = d.event_cursor
             WHERE d.project = $1 AND e.envelope_id = $2 AND d.event_cursor = $3 AND d.target_id = $4",
            &[&sender.project, &envelope, &event, &target],
        ).await?.ok_or_else(Failure::missing)?;
        return Err(Failure::conflict("webhook_delivery_not_retryable"));
    }
    Ok(Json(json!({"eventId": event, "targetId": target, "status": "pending"})))
}
