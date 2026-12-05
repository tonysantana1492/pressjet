use deadpool_postgres::Transaction;
use serde::Deserialize;

use super::super::{digest, new_id, oidc::Provider};
use super::{Failure, Result, sessions};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Signup {
    pub company_name: String,
    pub display_name: String,
}

impl Signup {
    pub fn validate(&self) -> Result<()> {
        for name in [&self.company_name, &self.display_name] {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
                return Err(Failure::bad("invalid_registration_name"));
            }
        }
        Ok(())
    }
}

pub(super) enum Access<'a> {
    Oidc(&'a Provider),
    Email,
}

pub(super) async fn session(
    tx: &Transaction<'_>,
    workspace: &str,
    identity: &str,
    token: &str,
    previous: Option<&str>,
    access: Access<'_>,
) -> Result<bool> {
    let (key, binding, email) = match access {
        Access::Oidc(provider) => (provider.session_key(), Some(provider.binding.as_str()), false),
        Access::Email => (crate::keys::digest("pressjet-cloud-email-session"), None, true),
    };
    let inserted = tx.execute(
        "INSERT INTO signing_panel_tokens
            (token_sha, key_digest, project, kind, expires_at, member_id, member_access_version,
             oidc_binding, email_access)
         SELECT $1,$2,m.workspace_id,'session',clock_timestamp() + make_interval(secs => $3::int),
                m.id,m.access_version,$4,$7
         FROM signing_cloud_members m WHERE m.workspace_id = $5 AND m.oidc_identity = $6 AND m.active
           AND (NOT $7::boolean OR EXISTS(SELECT 1 FROM signing_cloud_registrations r WHERE r.workspace_id = m.workspace_id))",
        &[&digest(token.as_bytes()), &&key[..], &sessions::SESSION_SECONDS,
          &binding, &workspace, &identity, &email],
    ).await?;
    if inserted == 0 {
        return Ok(false);
    }
    tx.execute(
        "DELETE FROM signing_panel_tokens
         WHERE (kind = 'session' AND token_sha = $1) OR expires_at <= clock_timestamp()",
        &[&previous],
    )
    .await?;
    Ok(true)
}

pub(super) async fn email_workspace(
    tx: &Transaction<'_>,
    identity: &str,
) -> Result<Option<String>> {
    let row = tx
        .query_opt(
            "SELECT m.workspace_id FROM signing_cloud_members m
         JOIN signing_cloud_registrations r ON r.workspace_id = m.workspace_id
         WHERE m.oidc_identity = $1 AND m.active
         ORDER BY (r.owner_id = m.id) DESC, m.workspace_id LIMIT 1",
            &[&identity],
        )
        .await?;
    Ok(row.map(|row| row.get(0)))
}

pub(super) async fn workspace(
    tx: &Transaction<'_>,
    identity: &str,
    signup: Option<(&str, &str)>,
) -> Result<Option<String>> {
    if signup.is_some() {
        // Concurrent verified signups for the same identity share one organization.
        tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))", &[&identity]).await?;
    }
    if let Some(row) = tx
        .query_opt(
            "SELECT workspace_id FROM signing_cloud_registrations WHERE identity = $1",
            &[&identity],
        )
        .await?
    {
        return Ok(Some(row.get(0)));
    }
    let Some((company, name)) = signup else { return Ok(None) };
    let workspace = format!("cloud_{}", new_id()?);
    let member = new_id()?;
    tx.execute(
        "INSERT INTO signing_cloud_organizations (id, display_name) VALUES ($1,$2)",
        &[&workspace, &company],
    )
    .await?;
    tx.execute(
        "INSERT INTO signing_cloud_workspaces (id, organization_id) VALUES ($1,$1)",
        &[&workspace],
    )
    .await?;
    tx.execute(
        "INSERT INTO signing_cloud_members (workspace_id, id, external_id, display_name, role, oidc_identity)
         VALUES ($1,$2,$3,$4,'admin',$3)",
        &[&workspace, &member, &identity, &name],
    ).await?;
    tx.execute(
        "INSERT INTO signing_cloud_registrations (identity, workspace_id, owner_id) VALUES ($1,$2,$3)",
        &[&identity, &workspace, &member],
    ).await?;
    tx.execute(
        "INSERT INTO signing_cloud_member_events (workspace_id, member_id, actor, kind, role, active, oidc_changed)
         VALUES ($1,$2,$3,'created','admin',true,true)",
        &[&workspace, &member, &format!("member:{member}")],
    ).await?;
    Ok(Some(workspace))
}
