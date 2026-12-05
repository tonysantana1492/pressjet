use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lettre::Address;
use serde::Deserialize;
use serde_json::json;

use super::super::{App, digest, email_access, new_id};
use super::registration::{self, Signup};
use super::{Failure, Result, read_body_limited, sessions};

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
    let address = input.email.trim();
    let invalid = || Failure::bad("invalid_account_email");
    if address.len() > 254 || !address.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(invalid());
    }
    app.mail_mode.check(address).map_err(|_| invalid())?;
    let parsed: Address = address.parse().map_err(|_| invalid())?;
    let email = format!("{}@{}", parsed.user(), parsed.domain().to_ascii_lowercase());
    let identity = format!("email:{}", digest(email.as_bytes()));
    let rate_key = digest(email.to_ascii_lowercase().as_bytes());
    let attempt = new_id()?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1, 1))", &[&rate_key]).await?;
    // Unknown sign-ins return the same response as queued requests. The rate limit also
    // applies to completed requests, so consuming a link cannot bypass the mail cooldown.
    tx.execute(
        "INSERT INTO signing_cloud_email_attempts
           (id, identity, email, rate_key, panel_origin, smtp, browser_sha, previous_session_sha,
            signup_company, signup_name, expires_at)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,clock_timestamp() + make_interval(secs => $11::int)
         WHERE ($9::text IS NOT NULL OR EXISTS(SELECT 1 FROM signing_cloud_registrations WHERE identity = $2))
           AND NOT EXISTS(SELECT 1 FROM signing_cloud_email_attempts
                          WHERE rate_key = $4 AND created_at > clock_timestamp() - interval '60 seconds')",
        &[&attempt, &identity, &email, &rate_key, &app.panel_origin, &app.mail_mode.smtp(),
          &digest(browser.as_bytes()), &previous,
          &input.signup.as_ref().map(|signup| signup.company_name.trim()),
          &input.signup.as_ref().map(|signup| signup.display_name.trim()),
          &email_access::LINK_SECONDS],
    ).await?;
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        [(header::SET_COOKIE, browser_cookie(secure, &browser, email_access::LINK_SECONDS))],
        Json(json!({"status": "check_email"})),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    token: String,
}

pub(super) async fn confirm(State(app): State<Arc<App>>, request: Request) -> Result<Response> {
    if !app.email_access.enabled() {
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
         RETURNING identity, previous_session_sha, signup_company, signup_name",
            &[&id, &browser, &app.panel_origin, &app.mail_mode.smtp()],
        )
        .await?
        .ok_or_else(invalid)?;
    let identity: &str = attempt.get(0);
    let signup = if app.email_access.signup() {
        attempt.get::<_, Option<&str>>(2).zip(attempt.get::<_, Option<&str>>(3))
    } else {
        None
    };
    let Some(workspace) = registration::workspace(&tx, identity, signup).await? else {
        tx.commit().await?;
        return Err(invalid());
    };
    if !registration::session(
        &tx,
        &workspace,
        identity,
        &session,
        attempt.get(1),
        registration::Access::Email,
    )
    .await?
    {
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
