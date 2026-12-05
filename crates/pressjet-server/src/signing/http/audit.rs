use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, header};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::App;
use super::{Failure, Kind, Result, bearer, cloud_team, mfa};

#[derive(Deserialize)]
pub(super) struct Cursor {
    #[serde(default)]
    after: i64,
}

async fn workspace(app: &App, headers: &HeaderMap) -> Result<String> {
    if headers.contains_key(header::AUTHORIZATION)
        && let Some(key) = app.keys.find(bearer(headers)?)
        && let Some(project) = app.audit_readers.get(&key.id)
    {
        if key.kind != Kind::Secret || !key.operations.is_empty() || key.sign_verification_codes {
            return Err(Failure::bad("invalid_audit_reader"));
        }
        return Ok(project.clone());
    }
    let actor = cloud_team::admin(app, headers).await?;
    if actor.owner().is_some() {
        mfa::require_fresh(app, headers).await?;
    }
    Ok(actor.workspace.project.clone())
}

pub(super) async fn list(
    State(app): State<Arc<App>>,
    Query(cursor): Query<Cursor>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let project = workspace(&app, &headers).await?;
    if cursor.after < 0 {
        return Err(Failure::bad("invalid_audit_cursor"));
    }
    // Capture the visible checkpoint and its page in the same database snapshot.
    let mut db = app.db.get().await?;
    let tx = db
        .build_transaction()
        .read_only(true)
        .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
        .start()
        .await?;
    let checkpoint = tx
        .query_opt(
            "SELECT position,head_sha FROM signing_cloud_audit_heads WHERE project=$1",
            &[&project],
        )
        .await?;
    let head = checkpoint.as_ref().map_or(0, |row| row.get::<_, i64>(0));
    if cursor.after > head {
        return Err(Failure::conflict("audit_cursor_ahead"));
    }
    let head_hash =
        checkpoint.as_ref().map_or_else(|| "0".repeat(64), |row| row.get::<_, String>(1));
    let rows = tx
        .query(
            "SELECT position,previous_sha,entry_sha,canonical_entry
         FROM signing_cloud_audit_entries WHERE project=$1 AND position>$2
         ORDER BY position LIMIT 100",
            &[&project, &cursor.after],
        )
        .await?;
    tx.commit().await?;
    let entries: Vec<_> = rows
        .iter()
        .map(|row| {
            json!({
                "position":row.get::<_,i64>(0),"previousSha256":row.get::<_,&str>(1),
                "sha256":row.get::<_,&str>(2),"entry":row.get::<_,&str>(3),
            })
        })
        .collect();
    Ok(Json(json!({
        "project":project, "entries":entries,
        "after":rows.last().map_or(cursor.after, |row|row.get::<_,i64>(0)),
        "checkpoint":{"position":head,"sha256":head_hash}
    })))
}
