//! Browser-bound authorization code flow for workspace sign-in and Cloud registration.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use deadpool_postgres::Transaction;
use serde::Deserialize;
use serde_json::json;

use super::super::{
    App, digest, new_id,
    oidc::{self, Provider, Scope},
};
use super::{Failure, Result, read_body_limited, sessions};

const ATTEMPT_SECONDS: i32 = 300;
const LOGIN_FAILED: &str = "oidc_sign_in_failed";
const NO_MEMBERSHIP: &str = "oidc_membership_required";
const REGISTRATION_REQUIRED: &str = "oidc_registration_required";

pub(super) fn path(provider: &str, endpoint: &str) -> String {
    format!("/v1/signing/oidc/{provider}/{endpoint}")
}

fn browser_cookie_name(secure: bool) -> &'static str {
    if secure { "__Host-pressjet-oidc" } else { "pressjet-oidc" }
}

fn browser_cookie(secure: bool, token: &str, seconds: i32) -> HeaderValue {
    let transport = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={seconds}{transport}",
        browser_cookie_name(secure),
    ))
    .expect("OIDC browser tokens are base64url")
}

pub(super) async fn start(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    let provider = app.oidc.get(&id).ok_or_else(Failure::missing)?;
    let (url, cookie) = begin(&app, provider, &headers, None).await?;
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(&url)).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Signup {
    company_name: String,
    display_name: String,
}

pub(super) async fn register(State(app): State<Arc<App>>, request: Request) -> Result<Response> {
    let (_, provider) = oidc::signup_provider(&app.oidc).ok_or_else(Failure::missing)?;
    let headers = request.headers().clone();
    sessions::require_panel_origin(&app, &headers)?;
    let (_, input): (_, Signup) = read_body_limited(&app, request, 4096).await?;
    for name in [&input.company_name, &input.display_name] {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
            return Err(Failure::bad("invalid_registration_name"));
        }
    }
    let (url, cookie) = begin(&app, provider, &headers, Some(input)).await?;
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"authorizationUrl": url}))).into_response())
}

async fn begin(
    app: &App,
    provider: &Provider,
    headers: &HeaderMap,
    signup: Option<Signup>,
) -> Result<(String, HeaderValue)> {
    let secure = app.panel_origin.starts_with("https://");
    let state = new_id()?;
    let browser = new_id()?;
    let nonce = new_id()?;
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let previous_session =
        sessions::cookie_token(headers, secure).map(|token| digest(token.as_bytes()));
    let connection = app.db.get().await?;
    connection
        .execute("DELETE FROM signing_oidc_attempts WHERE expires_at <= clock_timestamp()", &[])
        .await?;
    if let Some(previous_browser) = sessions::named_cookie(headers, browser_cookie_name(secure)) {
        connection
            .execute(
                "DELETE FROM signing_oidc_attempts WHERE browser_sha = $1",
                &[&digest(previous_browser.as_bytes())],
            )
            .await?;
    }
    connection
        .execute(
            "INSERT INTO signing_oidc_attempts
                (state_sha, browser_sha, provider_binding, nonce, verifier, previous_session_sha,
                 expires_at, signup_company, signup_name)
             VALUES ($1,$2,$3,$4,$5,$6,clock_timestamp() + make_interval(secs => $7::int),$8,$9)",
            &[
                &digest(state.as_bytes()),
                &digest(browser.as_bytes()),
                &provider.binding,
                &nonce,
                &verifier,
                &previous_session,
                &ATTEMPT_SECONDS,
                &signup.as_ref().map(|input| input.company_name.trim()),
                &signup.as_ref().map(|input| input.display_name.trim()),
            ],
        )
        .await?;
    let auth = provider.authorization_url(&state, &nonce, &verifier);
    Ok((auth.into(), browser_cookie(secure, &browser, ATTEMPT_SECONDS)))
}

#[derive(Deserialize)]
pub(super) struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
    iss: Option<String>,
}

pub(super) async fn callback(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<Callback>,
    headers: HeaderMap,
) -> Result<Response> {
    let provider = app.oidc.get(&id).ok_or_else(Failure::missing)?;
    let secure = app.panel_origin.starts_with("https://");
    match finish(&app, &id, provider, secure, &headers, query).await? {
        Ok(session) => {
            // Load the public shell first. Its same-origin session request can read a Strict
            // cookie even when the authorization redirect originated on another site.
            let mut response = Redirect::to("/?next=workspace").into_response();
            response.headers_mut().append(
                header::SET_COOKIE,
                sessions::cookie(secure, &session, sessions::SESSION_SECONDS),
            );
            response.headers_mut().append(header::SET_COOKIE, browser_cookie(secure, "", 0));
            Ok(response)
        }
        Err(reason) => Ok(Redirect::to(&format!("/?oidc={reason}")).into_response()),
    }
}

async fn finish(
    app: &Arc<App>,
    id: &str,
    provider: &Provider,
    secure: bool,
    headers: &HeaderMap,
    query: Callback,
) -> Result<std::result::Result<String, &'static str>> {
    let Some(state) = query.state.as_deref().filter(|value| sessions::token_is_well_formed(value))
    else {
        return Ok(Err(LOGIN_FAILED));
    };
    let Some(browser) = sessions::named_cookie(headers, browser_cookie_name(secure)) else {
        return Ok(Err(LOGIN_FAILED));
    };
    if query.iss.as_ref().is_some_and(|issuer| issuer != &provider.issuer) {
        return Ok(Err(LOGIN_FAILED));
    }
    let attempt = app.db.get().await?.query_opt(
        "DELETE FROM signing_oidc_attempts
         WHERE state_sha = $1 AND browser_sha = $2 AND provider_binding = $3 AND expires_at > clock_timestamp()
         RETURNING nonce, verifier, previous_session_sha, signup_company, signup_name",
        &[&digest(state.as_bytes()), &digest(browser.as_bytes()), &provider.binding],
    ).await?;
    let Some(attempt) = attempt else { return Ok(Err(LOGIN_FAILED)) };
    let Some(code) = query.code.filter(|code| {
        query.error.is_none()
            && !code.is_empty()
            && code.len() <= 4096
            && code.bytes().all(|byte| byte.is_ascii_graphic())
    }) else {
        return Ok(Err(LOGIN_FAILED));
    };
    let nonce: String = attempt.get(0);
    let verifier: String = attempt.get(1);
    let instance = app.clone();
    let provider_id = id.to_owned();
    let subject = tokio::task::spawn_blocking(move || {
        instance.oidc[&provider_id].authenticate(&code, &verifier, &nonce)
    })
    .await
    .map_err(|_| Failure::new(StatusCode::BAD_GATEWAY, "oidc_authentication_failed"))?;
    let subject = match subject {
        Ok(subject) => subject,
        Err(reason) => return Ok(Err(reason)),
    };
    let session = new_id()?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let identity = provider.external_id(&subject);
    let workspace = match &provider.scope {
        Scope::Workspace { id, .. } => id.clone(),
        Scope::Public { signup } => {
            let registration = if *signup {
                attempt.get::<_, Option<&str>>(3).zip(attempt.get::<_, Option<&str>>(4))
            } else {
                None
            };
            let Some(workspace) = registered_workspace(&tx, &identity, registration).await? else {
                return Ok(Err(REGISTRATION_REQUIRED));
            };
            workspace
        }
    };
    let inserted = tx.execute(
        "INSERT INTO signing_panel_tokens
            (token_sha, key_digest, project, kind, expires_at, member_id, member_access_version, oidc_binding)
         SELECT $1,$2,m.workspace_id,'session',clock_timestamp() + make_interval(secs => $3::int),m.id,m.access_version,$4
         FROM signing_cloud_members m WHERE m.workspace_id = $5 AND m.oidc_identity = $6 AND m.active",
        &[&digest(session.as_bytes()), &&provider.session_key()[..], &sessions::SESSION_SECONDS,
          &provider.binding, &workspace, &identity],
    ).await?;
    if inserted == 0 {
        return Ok(Err(NO_MEMBERSHIP));
    }
    let previous: Option<&str> = attempt.get(2);
    tx.execute(
        "DELETE FROM signing_panel_tokens WHERE token_sha = $1 AND kind = 'session'",
        &[&previous],
    )
    .await?;
    tx.execute("DELETE FROM signing_panel_tokens WHERE expires_at <= clock_timestamp()", &[])
        .await?;
    tx.commit().await?;
    Ok(Ok(session))
}

async fn registered_workspace(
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
