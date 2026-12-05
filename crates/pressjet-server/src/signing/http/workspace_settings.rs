use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::App;
use super::{Failure, Result, embed, managing_actor, read_body_limited, sessions};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Update {
    version: i64,
    brand_name: String,
    accent: String,
    embed_origins: Vec<String>,
    public_verification: bool,
    #[serde(default)]
    logo_png: Option<String>,
    #[serde(default)]
    remove_logo: bool,
    #[serde(default)]
    artifact_retention_days: Option<i32>,
}

pub(super) async fn get(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let actor = managing_actor(&app, &headers).await?;
    let row = app.db.get().await?.query_opt(
        "SELECT version,brand_name,accent,embed_origins,public_verification,logo_sha,artifact_retention_days FROM signing_cloud_workspace_settings WHERE project = $1",
        &[&actor.workspace.project],
    ).await?;
    let mut settings = json!({
        "version":0,"brandName":"","accent":"orange","embedOrigins":[],"publicVerification":false,
        "managedEmbedOrigins": actor.workspace.embed_origins,
        "logoUrl":null,"artifactRetentionDays":null,
    });
    if let Some(row) = row {
        settings["version"] = json!(row.get::<_, i64>(0));
        settings["brandName"] = json!(row.get::<_, &str>(1));
        settings["accent"] = json!(row.get::<_, &str>(2));
        settings["embedOrigins"] = json!(row.get::<_, Vec<String>>(3));
        settings["publicVerification"] = json!(row.get::<_, bool>(4));
        settings["artifactRetentionDays"] = json!(row.get::<_, Option<i32>>(6));
        if let Some(hash) = row.get::<_, Option<&str>>(5) {
            settings["logoUrl"] = json!(logo_url(&actor.workspace.project, hash));
        }
    }
    Ok(Json(settings))
}

pub(super) async fn update(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let actor = managing_actor(&app, request.headers()).await?;
    let (_, input): (_, Update) = read_body_limited(&app, request, 196 * 1024).await?;
    let brand = input.brand_name.trim();
    let mut distinct = HashSet::new();
    if input.version < 0
        || input.artifact_retention_days.is_some_and(|days| !(7..=3650).contains(&days))
        || brand.chars().count() > 80
        || brand.chars().any(char::is_control)
        || !matches!(input.accent.as_str(), "orange" | "blue" | "green" | "violet")
        || input.embed_origins.len() > 32
        || input.embed_origins.iter().any(|value| {
            value.len() > 253
                || embed::origin(value).is_none()
                || (app.panel_origin.starts_with("https://") && !value.starts_with("https://"))
                || !distinct.insert(value)
        })
    {
        return Err(Failure::bad("invalid_workspace_settings"));
    }
    if input.remove_logo && input.logo_png.is_some() {
        return Err(Failure::bad("invalid_workspace_settings"));
    }
    let logo = input
        .logo_png
        .as_ref()
        .map(|value| {
            let invalid = || Failure::bad("invalid_logo_png");
            let bytes = STANDARD.decode(value).map_err(|_| invalid())?;
            pressjet_engine::validate_signing_png(&bytes).map_err(|_| invalid())?;
            Ok::<_, Failure>(bytes)
        })
        .transpose()?;
    let hash = logo.as_ref().map(|bytes| super::super::digest(bytes));
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    tx.execute(
        "INSERT INTO signing_cloud_workspace_settings (project) VALUES ($1) ON CONFLICT DO NOTHING",
        &[&actor.workspace.project],
    )
    .await?;
    let row = tx
        .query_opt(
            "UPDATE signing_cloud_workspace_settings SET version = version + 1,
             brand_name = $3, accent = $4, embed_origins = $5, public_verification = $6,
             logo_png = CASE WHEN $9 THEN NULL ELSE COALESCE($7,logo_png) END,
             logo_sha = CASE WHEN $9 THEN NULL ELSE COALESCE($8,logo_sha) END,
             artifact_retention_days = $10
         WHERE project = $1 AND version = $2 RETURNING version",
            &[
                &actor.workspace.project,
                &input.version,
                &brand,
                &input.accent,
                &input.embed_origins,
                &input.public_verification,
                &logo,
                &hash,
                &input.remove_logo,
                &input.artifact_retention_days,
            ],
        )
        .await?
        .ok_or_else(|| Failure::conflict("workspace_settings_changed"))?;
    tx.commit().await?;
    Ok(Json(json!({"version":row.get::<_, i64>(0)})))
}

pub(super) fn logo_url(project: &str, hash: &str) -> String {
    format!(
        "/cloud/brand/{}/{hash}",
        url::form_urlencoded::byte_serialize(project.as_bytes())
            .collect::<String>()
            .replace('+', "%20")
    )
}

pub(super) async fn logo(
    State(app): State<Arc<App>>,
    Path((project, hash)): Path<(String, String)>,
) -> Result<Response> {
    if !super::personal::fingerprint(&hash) || project.len() > 128 {
        return Err(Failure::missing());
    }
    let row = app.db.get().await?.query_opt(
        "SELECT logo_png FROM signing_cloud_workspace_settings WHERE project = $1 AND logo_sha = $2",
        &[&project, &hash],
    ).await?.ok_or_else(Failure::missing)?;
    let png: Vec<u8> = row.get(0);
    Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verification {
    sha256: String,
}

pub(super) async fn verify(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    sessions::require_panel_origin(&app, request.headers())?;
    let (_, submitted): (_, Verification) = read_body_limited(&app, request, 256).await?;
    if !super::personal::fingerprint(&submitted.sha256) {
        return Err(Failure::bad("invalid_document_hash"));
    }
    let found: bool = app.db.get().await?.query_one(
        "SELECT EXISTS (
             SELECT 1 FROM signing_document_artifacts a
             JOIN signing_envelopes e ON e.id = a.envelope_id
             JOIN signing_cloud_workspace_settings s ON s.project = e.project
             WHERE a.pdf_sha = $1 AND e.status = 'available' AND e.artifacts_purged_at IS NULL AND e.public_verification AND s.public_verification
         )",
        &[&submitted.sha256],
    ).await?.get(0);
    Ok(Json(json!({"verified":found})))
}
