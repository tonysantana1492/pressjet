use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde_json::{Value, json};

use super::super::{App, certificate_providers::Csc};
use super::{Failure, Result, cloud::Open, editing_actor};
use pressjet_pades::Level;

pub(in crate::signing) fn minimum_level(policy: &str) -> Option<Level> {
    match policy {
        "advanced" => Some(Level::BLT),
        "qualified" => Some(Level::BLTA),
        _ => None,
    }
}

pub(super) fn provider<'a>(
    app: &'a App,
    workspace: &str,
    id: &str,
    policy: &str,
) -> Result<&'a Csc> {
    let level = minimum_level(policy).ok_or_else(|| Failure::bad("invalid_certificate_policy"))?;
    if app.personal_archive_level < level {
        return Err(Failure::conflict("certificate_archive_not_configured"));
    }
    app.certificate_providers
        .csc
        .get(id)
        .filter(|configuration| {
            configuration.assurance_enabled()
                && configuration.workspaces.iter().any(|allowed| allowed == workspace)
        })
        .ok_or_else(|| Failure::bad("certificate_provider_not_approved"))
}

pub(super) fn validate(app: &App, workspace: &str, input: &Open) -> Result<()> {
    match (input.certificate_policy.as_deref(), input.certificate_provider.as_deref()) {
        (None, None) => Ok(()),
        (Some(policy), Some(id)) if !input.regulated_records => {
            let approved = provider(app, workspace, id, policy)?;
            if input.recipients.iter().any(|person| {
                person.certificate_sha256.as_deref().is_none_or(|pin| {
                    approved.verified_credential(pin, policy == "qualified").is_none()
                })
            }) {
                return Err(Failure::bad("certificate_assurance_not_verified"));
            }
            Ok(())
        }
        _ => Err(Failure::bad("invalid_certificate_policy")),
    }
}

pub(super) async fn options(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let workspace = &actor.workspace.project;
    let mut options = Vec::new();
    for (id, configuration) in &app.certificate_providers.csc {
        let Some(oauth) = &configuration.oauth else { continue };
        for policy in ["advanced", "qualified"] {
            if provider(&app, workspace, id, policy).is_ok() {
                let pins = configuration.approved_pins(policy == "qualified");
                if !pins.is_empty() {
                    options.push(json!({"provider":id,"label":oauth.label,"policy":policy,"fingerprints":pins}));
                }
            }
        }
    }
    Ok(Json(json!({"options":options})))
}
