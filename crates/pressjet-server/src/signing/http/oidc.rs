//! Browser-bound authorization code flow for workspace sign-in and Cloud registration.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::json;

use super::super::{
    App, digest, new_id,
    oidc::{self, Method, Provider, Scope},
};
use super::registration::{self, Signup};
use super::{Failure, Result, email_access, read_body_limited, sessions};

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
struct Registration {
    company_name: String,
    display_name: String,
    method: Option<Method>,
    email: Option<String>,
}

pub(super) async fn register(State(app): State<Arc<App>>, request: Request) -> Result<Response> {
    if oidc::signup_providers(&app.oidc).next().is_none() {
        return Err(Failure::missing());
    }
    let headers = request.headers().clone();
    sessions::require_panel_origin(&app, &headers)?;
    let (_, input): (_, Registration) = read_body_limited(&app, request, 4096).await?;
    let provider = oidc::signup_providers(&app.oidc)
        .find(|provider| provider.method == input.method)
        .ok_or_else(Failure::missing)?;
    let signup = Signup { company_name: input.company_name, display_name: input.display_name };
    signup.validate()?;
    let email = if provider.method.is_some() {
        Some(email_access::address(&app, input.email.as_deref().unwrap_or_default())?)
    } else {
        None
    };
    let (url, cookie) = begin(&app, provider, &headers, Some((signup, email))).await?;
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"authorizationUrl": url}))).into_response())
}

async fn begin(
    app: &App,
    provider: &Provider,
    headers: &HeaderMap,
    signup: Option<(Signup, Option<String>)>,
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
                 expires_at, signup_company, signup_name, signup_email)
             VALUES ($1,$2,$3,$4,$5,$6,clock_timestamp() + make_interval(secs => $7::int),$8,$9,$10)",
            &[
                &digest(state.as_bytes()),
                &digest(browser.as_bytes()),
                &provider.binding,
                &nonce,
                &verifier,
                &previous_session,
                &ATTEMPT_SECONDS,
                &signup.as_ref().map(|(input, _)| input.company_name.trim()),
                &signup.as_ref().map(|(input, _)| input.display_name.trim()),
                &signup.as_ref().and_then(|(_, email)| email.as_deref()),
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

enum Completion {
    Session(String),
    VerifyEmail(HeaderValue),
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
        Ok(Completion::Session(session)) => {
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
        Ok(Completion::VerifyEmail(cookie)) => {
            let mut response = Redirect::to("/email-access?verify=1").into_response();
            response.headers_mut().append(header::SET_COOKIE, cookie);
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
) -> Result<std::result::Result<Completion, &'static str>> {
    let Some(state) = query.state.as_deref().filter(|value| sessions::token_is_well_formed(value))
    else {
        return Ok(Err(LOGIN_FAILED));
    };
    let Some(browser) = sessions::named_cookie(headers, browser_cookie_name(secure)) else {
        return Ok(Err(LOGIN_FAILED));
    };
    let attempt = app.db.get().await?.query_opt(
        "DELETE FROM signing_oidc_attempts
         WHERE state_sha = $1 AND browser_sha = $2 AND provider_binding = $3 AND expires_at > clock_timestamp()
         RETURNING nonce, verifier, previous_session_sha, signup_company, signup_name, signup_email",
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
    let identity = tokio::task::spawn_blocking(move || {
        instance.oidc[&provider_id].authenticate(&code, &verifier, &nonce, query.iss.as_deref())
    })
    .await
    .map_err(|_| Failure::new(StatusCode::BAD_GATEWAY, "oidc_authentication_failed"))?;
    let identity = match identity {
        Ok(identity) => identity,
        Err(reason) => return Ok(Err(reason)),
    };
    let session = new_id()?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let previous: Option<&str> = attempt.get(2);
    let workspace = match &provider.scope {
        Scope::Workspace { id, .. } => id.clone(),
        Scope::Public { signup } => {
            let registration = if *signup {
                attempt.get::<_, Option<&str>>(3).zip(attempt.get::<_, Option<&str>>(4))
            } else {
                None
            };
            let direct = provider.method.is_some();
            let immediate = registration.filter(|_| !direct);
            match registration::workspace(&tx, &identity, immediate).await? {
                Some(workspace) => workspace,
                None => {
                    let Some((names, email)) =
                        registration.zip(attempt.get::<_, Option<&str>>(5)).filter(|_| direct)
                    else {
                        return Ok(Err(REGISTRATION_REQUIRED));
                    };
                    let Some(cookie) = email_access::verify_signup(
                        app, &tx, provider, &identity, names, email, previous,
                    )
                    .await?
                    else {
                        return Ok(Err("oidc_email_cooldown"));
                    };
                    tx.commit().await?;
                    return Ok(Ok(Completion::VerifyEmail(cookie)));
                }
            }
        }
    };
    if !registration::session(
        &tx,
        &workspace,
        &identity,
        &session,
        previous,
        registration::Access::Oidc(provider),
    )
    .await?
    {
        return Ok(Err(NO_MEMBERSHIP));
    }
    tx.commit().await?;
    Ok(Ok(Completion::Session(session)))
}
