//! Recipient identity verification using the hosted eID Easy OAuth service.
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Redirect;
use serde::Deserialize;
use serde_json::{Value, json};
use url::{Url, form_urlencoded};
use zeroize::Zeroizing;

use super::super::{App, database, digest, new_id, optional, otp};
use super::{Failure, Result, read_body_limited, sessions, token_sha};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Config {
    origin: String,
    client_id: String,
    client_secret: String,
    workspaces: Vec<String>,
    methods: Vec<String>,
}

fn valid_method(value: &str) -> bool {
    (1..=80).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

impl Config {
    pub(crate) fn read(panel: &str) -> std::result::Result<Option<Self>, String> {
        let Some(file) = optional("PRESSJET_CLOUD_EIDEASY_IDENTITY_FILE")? else { return Ok(None) };
        let data =
            std::fs::read(file).map_err(|_| "Cannot read the eID Easy identity configuration")?;
        let config: Self =
            serde_json::from_slice(&data).map_err(|_| "Invalid eID Easy identity configuration")?;
        let origin = Url::parse(&config.origin).map_err(|_| "Invalid eID Easy identity origin")?;
        let official = matches!(origin.host_str(), Some("id.eideasy.com" | "test.eideasy.com"))
            && origin.scheme() == "https"
            && origin.port().is_none();
        let local = panel.starts_with("http://")
            && origin.scheme() == "http"
            && origin.host_str() == Some("127.0.0.1");
        if origin.origin().ascii_serialization() != config.origin
            || !(official || local)
            || config.client_id.trim().is_empty()
            || config.client_secret.trim().is_empty()
            || config.workspaces.is_empty()
            || config.methods.is_empty()
            || config.methods.iter().any(|method| !valid_method(method))
        {
            return Err(
                "Invalid eID Easy identity origin, credentials, workspaces or methods".into()
            );
        }
        Ok(Some(config))
    }

    pub(super) fn allows(&self, workspace: &str) -> bool {
        self.workspaces.iter().any(|allowed| allowed == workspace)
    }

    fn identify(&self, redirect: &str, code: &str, expected: &str) -> Option<String> {
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.append_pair("grant_type", "authorization_code")
            .append_pair("client_id", &self.client_id)
            .append_pair("client_secret", &self.client_secret)
            .append_pair("redirect_uri", redirect)
            .append_pair("code", code);
        let form = Zeroizing::new(form.finish());
        let agent = crate::webhook_transport::agent(Duration::from_secs(8));
        let token: AccessToken = read_json(
            agent
                .post(format!("{}/oauth/access_token", self.origin))
                .header("Content-Type", "application/x-www-form-urlencoded")
                .send(form.as_bytes())
                .ok()?,
        )?;
        let AccessToken { access_token, token_type } = token;
        let token = Zeroizing::new(access_token);
        if !token_type.eq_ignore_ascii_case("bearer")
            || token.is_empty()
            || token.len() > 8192
            || !token.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return None;
        }
        let authorization = Zeroizing::new(format!("Bearer {}", *token));
        let identity: Identity = read_json(
            agent
                .get(format!("{}/api/v2/user_data", self.origin))
                .header("Authorization", &*authorization)
                .call()
                .ok()?,
        )?;
        if identity.status != "OK"
            || identity.firstname.trim().is_empty()
            || identity.lastname.trim().is_empty()
            || !self.methods.contains(&identity.current_login_method)
            || !same_name(expected, &format!("{} {}", identity.firstname, identity.lastname))
        {
            return None;
        }
        Some(identity.current_login_method)
    }
}

fn same_name(expected: &str, verified: &str) -> bool {
    let normalize =
        |value: &str| value.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    normalize(expected) == normalize(verified)
}

#[derive(Deserialize)]
struct AccessToken {
    access_token: String,
    token_type: String,
}

#[derive(Deserialize)]
struct Identity {
    status: String,
    firstname: String,
    lastname: String,
    current_login_method: String,
}

fn read_json<T: serde::de::DeserializeOwned>(
    mut response: ureq::http::Response<ureq::Body>,
) -> Option<T> {
    if response.status().as_u16() != 200 {
        return None;
    }
    let body =
        Zeroizing::new(response.body_mut().with_config().limit(32 * 1024).read_to_vec().ok()?);
    serde_json::from_slice(&body).ok()
}

fn cookie_name(secure: bool) -> &'static str {
    if secure { "__Host-pressjet-eid" } else { "pressjet-eid" }
}

pub(super) fn browser(app: &App, headers: &HeaderMap) -> Result<String> {
    sessions::named_cookie(headers, cookie_name(app.panel_origin.starts_with("https://")))
        .map(|token| digest(token.as_bytes()))
        .ok_or_else(Failure::missing)
}

pub(super) async fn verified(
    db: &impl deadpool_postgres::GenericClient,
    participant: &str,
    invitation: &str,
    browser: &str,
) -> Result<Option<tokio_postgres::Row>> {
    Ok(db
        .query_opt(
            "SELECT id,decision_sha,method FROM signing_cloud_eid_attempts
         WHERE participant_id=$1 AND invitation_sha=$2 AND browser_sha=$3
           AND status='verified' AND expires_at>clock_timestamp()",
            &[&participant, &invitation, &browser],
        )
        .await?)
}

pub(super) async fn availability(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = super::editing_actor(&app, &headers).await?;
    Ok(Json(
        json!({"available": app.eid_identity.as_ref().is_some_and(|cfg| cfg.allows(&actor.workspace.project))}),
    ))
}

fn redirect_uri(app: &App) -> String {
    format!("{}/cloud/eid/callback", app.panel_origin)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    decision_sha256: Option<String>,
}

pub(super) async fn start(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<([(header::HeaderName, HeaderValue); 1], Json<Value>)> {
    let secure = sessions::require_panel_origin(&app, request.headers())?;
    let hash = token_sha(request.headers())?;
    let existing =
        sessions::named_cookie(request.headers(), cookie_name(secure)).map(str::to_owned);
    let (_, input): (_, Start) = read_body_limited(&app, request, 1024).await?;
    if input.decision_sha256.as_deref().is_some_and(|value| !super::personal::fingerprint(value)) {
        return Err(Failure::bad("invalid_decision_hash"));
    }
    let config =
        app.eid_identity.as_ref().ok_or_else(|| Failure::conflict("eid_identity_unavailable"))?;
    let connection = app.db.get().await?;
    let recipient = connection
        .query_opt(
            "SELECT id, project FROM signing_cloud_eid_recipients WHERE token_sha=$1
           AND ($2::text IS NULL OR decision_challenge)",
            &[&hash, &input.decision_sha256],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if !config.allows(recipient.get(1)) {
        return Err(Failure::conflict("eid_identity_unavailable"));
    }
    let id = new_id()?;
    let state = new_id()?;
    let browser = match existing {
        Some(cookie) => cookie,
        None => new_id()?,
    };
    let participant: &str = recipient.get(0);
    connection.execute(
        "DELETE FROM signing_cloud_eid_attempts WHERE participant_id=$1 AND expires_at <= clock_timestamp()",
        &[&participant],
    ).await?;
    let count = connection.execute(
        "INSERT INTO signing_cloud_eid_attempts (id, participant_id, invitation_sha, browser_sha, state_sha, decision_sha)
         SELECT $1,id,token_sha,$3,$4,$5 FROM signing_cloud_eid_recipients WHERE id=$2 AND token_sha=$6
         ON CONFLICT (participant_id,browser_sha) DO UPDATE SET
           id=EXCLUDED.id,invitation_sha=EXCLUDED.invitation_sha,state_sha=EXCLUDED.state_sha,
           decision_sha=EXCLUDED.decision_sha,status='waiting',verified_at=NULL,method=NULL,expires_at=EXCLUDED.expires_at
         WHERE signing_cloud_eid_attempts.status<>'processing'",
        &[&id,&participant,&digest(browser.as_bytes()),&digest(state.as_bytes()),&input.decision_sha256,&hash],
    ).await?;
    if count == 0 {
        return Err(Failure::conflict("eid_identity_in_progress"));
    }
    let mut url = Url::parse(&format!("{}/oauth/authorize", config.origin))
        .map_err(|_| Failure::internal())?;
    url.query_pairs_mut()
        .append_pair("client_id", &config.client_id)
        .append_pair("redirect_uri", &redirect_uri(&app))
        .append_pair("response_type", "code")
        .append_pair("state", &state);
    let cookie = HeaderValue::from_str(&format!(
        "{}={browser}; Path=/; HttpOnly; SameSite=Lax; Max-Age=1800{}",
        cookie_name(secure),
        if secure { "; Secure" } else { "" }
    ))
    .map_err(|_| Failure::internal())?;
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"id":id,"url":url.as_str()}))))
}

#[derive(Deserialize)]
pub(super) struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

pub(super) async fn callback(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(input): Query<Callback>,
) -> Result<Redirect> {
    let config = app.eid_identity.as_ref().ok_or_else(Failure::missing)?;
    let browser = browser(&app, &headers)?;
    if !sessions::token_is_well_formed(&input.state) {
        return Err(Failure::missing());
    }
    let row = app.db.get().await?.query_opt(
        "UPDATE signing_cloud_eid_attempts a SET status='processing'
         FROM signing_cloud_eid_recipients p WHERE a.participant_id=p.id AND a.invitation_sha=p.token_sha
           AND a.state_sha=$1 AND a.browser_sha=$2 AND a.status='waiting' AND a.expires_at>clock_timestamp()
         RETURNING a.id,p.project,p.expected_name",
        &[&digest(input.state.as_bytes()),&browser],
    ).await?.ok_or_else(Failure::missing)?;
    let id: String = row.get(0);
    let workspace: String = row.get(1);
    let name: String = row.get(2);
    let code = input.code.filter(|value| {
        input.error.is_none()
            && config.allows(&workspace)
            && (1..=4096).contains(&value.len())
            && value.bytes().all(|byte| byte.is_ascii_graphic())
    });
    let method = if let Some(code) = code {
        let redirect = redirect_uri(&app);
        let verify = app.clone();
        tokio::task::spawn_blocking(move || {
            let code = Zeroizing::new(code);
            verify.eid_identity.as_ref()?.identify(&redirect, &code, &name)
        })
        .await
        .map_err(|_| Failure::internal())?
    } else {
        None
    };
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    tx.query_opt(
        "SELECT e.id FROM signing_cloud_eid_attempts a
         JOIN signing_participants p ON p.id=a.participant_id
         JOIN signing_envelopes e ON e.id=p.envelope_id WHERE a.id=$1 FOR UPDATE OF e",
        &[&id],
    )
    .await?;
    let changed = tx.query_opt(
        "UPDATE signing_cloud_eid_attempts a SET
            status=CASE WHEN $2::text IS NULL THEN 'denied' ELSE 'verified' END,
            verified_at=CASE WHEN $2::text IS NOT NULL THEN clock_timestamp() END,
            expires_at=CASE WHEN $2::text IS NULL THEN a.expires_at ELSE clock_timestamp()+interval '20 minutes' END,
            method=$2
         FROM signing_cloud_eid_recipients p WHERE a.id=$1 AND a.status='processing'
           AND a.expires_at>clock_timestamp() AND a.participant_id=p.id AND a.invitation_sha=p.token_sha
         RETURNING p.envelope_id, p.id",
        &[&id,&method],
    ).await?;
    if let Some((row, method)) = changed.zip(method) {
        database::cloud_event(&tx, row.get(0), "identity_verified", &json!({
            "participantId":row.get::<_, &str>(1), "identityProvider":"eid_easy", "identityMethod":method,
        })).await?;
    }
    tx.commit().await?;
    Ok(Redirect::to("/cloud/eid/return"))
}

pub(super) async fn result(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let hash = token_sha(&headers)?;
    let browser = browser(&app, &headers)?;
    let row = app.db.get().await?.query_opt(
        "SELECT a.status,p.id FROM signing_cloud_eid_attempts a JOIN signing_cloud_eid_recipients p
           ON a.participant_id=p.id AND a.invitation_sha=p.token_sha
         WHERE a.id=$1 AND a.invitation_sha=$2 AND a.browser_sha=$3 AND a.expires_at>clock_timestamp()",
        &[&id,&hash,&browser],
    ).await?.ok_or_else(Failure::missing)?;
    let status: &str = row.get(0);
    let proof = (status == "verified").then(|| otp::proof(&app.link_secret, row.get(1), &id));
    Ok(Json(json!({"status":status,"accessToken":proof})))
}
