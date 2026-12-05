use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::HeaderMap;
use deadpool_postgres::Transaction;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, digest};
use super::{Failure, Result, cloud, cloud_team, mfa, read_body_limited};

pub(super) fn consent(kind: &str, custom: Option<&str>) -> (String, String) {
    let (version, standard) = cloud::decision_consent(kind);
    match custom {
        Some(custom) => {
            let disclosure = format!("{standard}\n\n{custom}");
            (format!("workspace-sha256:{}", digest(disclosure.as_bytes())), disclosure)
        }
        None => (version.to_owned(), standard.to_owned()),
    }
}

pub(super) async fn snapshot(
    tx: &Transaction<'_>,
    workspace: &str,
    regulated: bool,
) -> Result<Option<String>> {
    // Serialize policy activation with each new envelope while allowing concurrent sends.
    tx.query_one("SELECT pg_advisory_xact_lock_shared(hashtextextended($1, 7721))", &[&workspace])
        .await?;
    let policy = tx
        .query_opt(
            "SELECT consent,require_regulated_records FROM signing_cloud_agreement_policies WHERE project=$1",
            &[&workspace],
        )
        .await?;
    if !regulated && policy.as_ref().is_some_and(|row| row.get::<_, bool>(1)) {
        return Err(Failure::conflict("regulated_records_required"));
    }
    Ok(policy.and_then(|row| row.get(0)))
}

pub(super) async fn get(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let actor = cloud_team::admin(&app, &headers).await?;
    let row = app.db.get().await?.query_opt(
        "SELECT version,consent,require_regulated_records FROM signing_cloud_agreement_policies WHERE project=$1",
        &[&actor.workspace.project],
    ).await?;
    Ok(Json(row.map_or_else(||json!({"version":0,"consent":null,"requireRegulatedRecords":false}), |row| json!({
        "version":row.get::<_,i64>(0),"consent":row.get::<_,Option<&str>>(1),"requireRegulatedRecords":row.get::<_,bool>(2),
    }))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Edit {
    version: i64,
    consent: Option<String>,
    require_regulated_records: bool,
}

pub(super) async fn put(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let actor = cloud_team::admin(&app, request.headers()).await?;
    if actor.owner().is_some() {
        mfa::require_fresh(&app, request.headers()).await?;
    }
    let (_, input): (_, Edit) = read_body_limited(&app, request, 32 * 1024).await?;
    let normalized = input.consent.as_deref().map(|value| value.replace("\r\n", "\n"));
    let consent = normalized.as_deref().map(str::trim).filter(|value| !value.is_empty());
    if input.version < 0
        || consent.is_some_and(|value| {
            value.chars().count() > 6000
                || value.chars().any(|char| char.is_control() && char != '\n' && char != '\t')
        })
    {
        return Err(Failure::bad("invalid_agreement_policy"));
    }
    if input.require_regulated_records && !app.mail_mode.enabled() {
        return Err(Failure::conflict("email_delivery_disabled"));
    }
    let workspace = &actor.workspace.project;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1,7721))", &[workspace]).await?;
    let row=tx.query_opt(
        "INSERT INTO signing_cloud_agreement_policies(project,version,consent,require_regulated_records)
         SELECT $1,1,$3,$4 WHERE $2::bigint=0 OR EXISTS
             (SELECT 1 FROM signing_cloud_agreement_policies WHERE project=$1)
         ON CONFLICT(project) DO UPDATE SET version=signing_cloud_agreement_policies.version+1,
           consent=EXCLUDED.consent,require_regulated_records=EXCLUDED.require_regulated_records
         WHERE signing_cloud_agreement_policies.version=$2 RETURNING version",
        &[workspace,&input.version,&consent,&input.require_regulated_records],
    ).await?.ok_or_else(||Failure::conflict("agreement_policy_changed"))?;
    mfa::record(&*tx, workspace, &mfa::principal(&actor), "agreement_policy_changed").await?;
    tx.commit().await?;
    Ok(Json(json!({"version":row.get::<_,i64>(0)})))
}
