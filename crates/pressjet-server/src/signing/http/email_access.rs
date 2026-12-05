use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use deadpool_postgres::Transaction;
use lettre::Address;
use serde::Deserialize;
use serde_json::json;

use super::super::{App, digest, email_access, new_id, oidc::Provider};
use super::registration::{self, Signup};
use super::{Failure, Result, read_body_limited, sessions, team_invites};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    email: String,
    signup: Option<Signup>,
}

fn browser_name(secure: bool) -> &'static str {
    if secure { "__Host-pressjet-email" } else { "pressjet-email" }
}

fn browser_cookie(secure: bool, token: &str, seconds: i32) -> HeaderValue {
    let transport = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}{transport}",
        browser_name(secure),
    ))
    .expect("email browser tokens are base64url")
}

pub(super) async fn start(State(app): State<Arc<App>>, request: Request) -> Result<Response> {
    if !app.email_access.enabled() {
        return Err(Failure::missing());
    }
    let secure = sessions::require_panel_origin(&app, request.headers())?;
    let browser = sessions::named_cookie(request.headers(), browser_name(secure))
        .map(str::to_owned)
        .map_or_else(new_id, Ok)?;
    let previous =
        sessions::cookie_token(request.headers(), secure).map(|token| digest(token.as_bytes()));
    let (_, input): (_, Start) = read_body_limited(&app, request, 4096).await?;
    if let Some(signup) = &input.signup {
        if !app.email_access.signup() {
            return Err(Failure::missing());
        }
        signup.validate()?;
    }
    let email = address(&app, &input.email)?;
    let identity = identity(&email);
    let signup =
        input.signup.as_ref().map(|names| (names.company_name.trim(), names.display_name.trim()));
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    enqueue(
        &app,
        &tx,
        Challenge {
            email: &email,
            identity: &identity,
            browser: &browser,
            previous: previous.as_deref(),
            signup,
            oidc_binding: None,
            team_invite_id: None,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        [(header::SET_COOKIE, browser_cookie(secure, &browser, email_access::LINK_SECONDS))],
        Json(json!({"status": "check_email"})),
    )
        .into_response())
}

pub(super) fn social_enabled(app: &App) -> bool {
    app.oidc.values().any(|provider| provider.method.is_some() && provider.signup())
}

pub(super) fn address(app: &App, email: &str) -> Result<String> {
    let address = email.trim();
    let invalid = || Failure::bad("invalid_account_email");
    if address.len() > 254 || !address.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(invalid());
    }
    app.mail_mode.check(address).map_err(|_| invalid())?;
    let parsed: Address = address.parse().map_err(|_| invalid())?;
    Ok(format!("{}@{}", parsed.user(), parsed.domain().to_ascii_lowercase()))
}

pub(super) fn identity(email: &str) -> String {
    format!("email:{}", digest(email.as_bytes()))
}

struct Challenge<'a> {
    email: &'a str,
    identity: &'a str,
    browser: &'a str,
    previous: Option<&'a str>,
    signup: Option<(&'a str, &'a str)>,
    oidc_binding: Option<&'a str>,
    team_invite_id: Option<&'a str>,
}

async fn enqueue(app: &App, tx: &Transaction<'_>, challenge: Challenge<'_>) -> Result<bool> {
    let rate_key = digest(challenge.email.to_ascii_lowercase().as_bytes());
    let attempt = new_id()?;
    let browser_sha = digest(challenge.browser.as_bytes());
    let (company, name) = challenge.signup.unzip();
    tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1, 1))", &[&rate_key]).await?;
    // Consuming a link leaves its cooldown in place.
    let queued = tx.execute(
        "INSERT INTO signing_cloud_email_attempts
           (id, identity, email, rate_key, panel_origin, smtp, browser_sha, previous_session_sha,
            signup_company, signup_name, expires_at, oidc_binding, team_invite_id)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,clock_timestamp() + make_interval(secs => $11::int),$12,$13
         WHERE ($9::text IS NOT NULL OR $13::text IS NOT NULL OR EXISTS(
           SELECT 1 FROM signing_cloud_members m JOIN signing_cloud_registrations r ON r.workspace_id = m.workspace_id
           WHERE m.oidc_identity = $2 AND m.active))
           AND NOT EXISTS(SELECT 1 FROM signing_cloud_email_attempts
                          WHERE rate_key = $4 AND created_at > clock_timestamp() - interval '60 seconds')",
        &[&attempt, &challenge.identity, &challenge.email, &rate_key, &app.panel_origin,
          &app.mail_mode.smtp(), &browser_sha, &challenge.previous, &company, &name,
          &email_access::LINK_SECONDS, &challenge.oidc_binding, &challenge.team_invite_id],
    ).await?;
    Ok(queued != 0)
}

pub(super) async fn verify_signup(
    app: &App,
    tx: &Transaction<'_>,
    provider: &Provider,
    identity: &str,
    names: (&str, &str),
    email: &str,
    previous: Option<&str>,
) -> Result<Option<HeaderValue>> {
    let browser = new_id()?;
    let queued = enqueue(
        app,
        tx,
        Challenge {
            email,
            identity,
            browser: &browser,
            previous,
            signup: Some(names),
            oidc_binding: Some(&provider.binding),
            team_invite_id: None,
        },
    )
    .await?;
    Ok(queued.then(|| {
        browser_cookie(
            app.panel_origin.starts_with("https://"),
            &browser,
            email_access::LINK_SECONDS,
        )
    }))
}

pub(super) async fn verify_team_invite(
    app: &App,
    tx: &Transaction<'_>,
    id: &str,
    email: &str,
    identity: &str,
    previous: Option<&str>,
) -> Result<Option<HeaderValue>> {
    let browser = new_id()?;
    let queued = enqueue(
        app,
        tx,
        Challenge {
            email,
            identity,
            browser: &browser,
            previous,
            signup: None,
            oidc_binding: None,
            team_invite_id: Some(id),
        },
    )
    .await?;
    Ok(queued.then(|| {
        browser_cookie(
            app.panel_origin.starts_with("https://"),
            &browser,
            email_access::LINK_SECONDS,
        )
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    token: String,
}

pub(super) async fn confirm(State(app): State<Arc<App>>, request: Request) -> Result<Response> {
    if !app.email_access.enabled() && !social_enabled(&app) {
        return Err(Failure::missing());
    }
    let secure = sessions::require_panel_origin(&app, request.headers())?;
    let invalid = || Failure::new(StatusCode::UNAUTHORIZED, "invalid_email_access_link");
    let browser = sessions::named_cookie(request.headers(), browser_name(secure))
        .map(|value| digest(value.as_bytes()))
        .ok_or_else(invalid)?;
    let (_, input): (_, Confirmation) = read_body_limited(&app, request, 1024).await?;
    let (id, proof) = input.token.split_once('.').ok_or_else(invalid)?;
    if !sessions::token_is_well_formed(id)
        || !crate::server::same_bytes(
            proof.as_bytes(),
            email_access::proof(&app.link_secret, id).as_bytes(),
        )
    {
        return Err(invalid());
    }
    let session = new_id()?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let attempt = tx
        .query_opt(
            "UPDATE signing_cloud_email_attempts SET used_at = clock_timestamp()
         WHERE id = $1 AND browser_sha = $2 AND panel_origin = $3 AND smtp = $4
           AND expires_at > clock_timestamp() AND used_at IS NULL
         RETURNING identity, previous_session_sha, signup_company, signup_name, oidc_binding, team_invite_id",
            &[&id, &browser, &app.panel_origin, &app.mail_mode.smtp()],
        )
        .await?
        .ok_or_else(invalid)?;
    let identity: &str = attempt.get(0);
    let names = attempt.get::<_, Option<&str>>(2).zip(attempt.get::<_, Option<&str>>(3));
    let (workspace, access) = if let Some(invite) = attempt.get::<_, Option<&str>>(5) {
        if !app.email_access.enabled() {
            return Err(invalid());
        }
        (
            Some(team_invites::accept(&app, &tx, invite, identity).await?),
            registration::Access::Email,
        )
    } else if let Some(binding) = attempt.get::<_, Option<&str>>(4) {
        let provider = app
            .oidc
            .values()
            .find(|provider| {
                provider.binding == binding && provider.method.is_some() && provider.signup()
            })
            .ok_or_else(invalid)?;
        (
            registration::workspace(&tx, identity, Some(names.ok_or_else(invalid)?)).await?,
            registration::Access::Oidc(provider),
        )
    } else if app.email_access.enabled() {
        let workspace = if let Some(names) = names.filter(|_| app.email_access.signup()) {
            registration::workspace(&tx, identity, Some(names)).await?
        } else {
            registration::email_workspace(&tx, identity).await?
        };
        (workspace, registration::Access::Email)
    } else {
        return Err(invalid());
    };
    let Some(workspace) = workspace else {
        tx.commit().await?;
        return Err(invalid());
    };
    if !registration::session(&tx, &workspace, identity, &session, attempt.get(1), access).await? {
        tx.commit().await?;
        return Err(invalid());
    }
    tx.commit().await?;
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .append(header::SET_COOKIE, sessions::cookie(secure, &session, sessions::SESSION_SECONDS));
    response.headers_mut().append(header::SET_COOKIE, browser_cookie(secure, "", 0));
    Ok(response)
}
