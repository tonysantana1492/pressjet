use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::Sha256;
use tokio_postgres::GenericClient;

use super::super::{App, digest, new_id};
use super::{Actor, Failure, Result, cloud_team, read_body_limited, sessions};

pub(super) const REQUIRED: &str = "second_factor_required";

struct Scope {
    project: String,
    member: String,
    session: String,
}

impl Scope {
    async fn authenticate(app: &App, headers: &HeaderMap, mutation: bool) -> Result<Self> {
        if mutation {
            sessions::require_panel_origin(app, headers)?;
        }
        let token = sessions::session_token(app, headers)?;
        let (actor, _) = sessions::account(app, token).await?;
        let member = actor.owner().ok_or_else(Failure::missing)?.to_owned();
        Ok(Self {
            member,
            project: actor.workspace.project.clone(),
            session: digest(token.as_bytes()),
        })
    }

    async fn lock(&self, tx: &deadpool_postgres::Transaction<'_>) -> Result<()> {
        // Lock the membership before changing factors. Reconfirm the session after a concurrent
        // revocation or workspace switch, even when it passed the entry-point check.
        tx.query_opt(
            "SELECT 1 FROM signing_cloud_members m JOIN signing_panel_tokens t
                 ON t.project=m.workspace_id AND t.member_id=m.id AND t.member_access_version=m.access_version
             WHERE m.workspace_id=$1 AND m.id=$2 AND m.active AND t.token_sha=$3
                 AND t.kind='session' AND t.expires_at > clock_timestamp() FOR UPDATE OF m,t",
            &[&self.project, &self.member, &self.session],
        ).await?.ok_or_else(Failure::missing)?;
        Ok(())
    }
}

pub(super) async fn record(
    db: &impl GenericClient,
    project: &str,
    principal: &str,
    kind: &str,
) -> Result<()> {
    record_target(db, project, principal, None, kind).await
}

pub(super) async fn record_target(
    db: &impl GenericClient,
    project: &str,
    principal: &str,
    target: Option<&str>,
    kind: &str,
) -> Result<()> {
    db.execute(
        "INSERT INTO signing_cloud_security_events (project,actor,kind,target) VALUES ($1,$2,$3,$4)",
        &[&project, &principal, &kind, &target],
    )
    .await?;
    Ok(())
}

pub(super) fn principal(actor: &Actor<'_>) -> String {
    match actor.owner() {
        Some(id) => format!("member:{id}"),
        None => format!("key:{}", actor.key_id),
    }
}

pub(super) fn factor_secret(root: &[u8], salt: &str) -> zeroize::Zeroizing<[u8; 20]> {
    let mut mac = Hmac::<Sha256>::new_from_slice(root).expect("valid HMAC key");
    mac.update(b"pressjet-cloud-authenticator-v1\0");
    mac.update(salt.as_bytes());
    let mut secret = zeroize::Zeroizing::new([0; 20]);
    secret.copy_from_slice(&mac.finalize().into_bytes()[..20]);
    secret
}

fn base32(bytes: &[u8; 20]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    // Twenty bytes encode as exactly four groups of eight characters.
    bytes
        .as_chunks::<5>()
        .0
        .iter()
        .flat_map(|part| {
            let bits = u64::from_be_bytes([0, 0, 0, part[0], part[1], part[2], part[3], part[4]]);
            (0..8).rev().map(move |index| ALPHABET[((bits >> (index * 5)) & 31) as usize] as char)
        })
        .collect()
}

pub(super) fn totp(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("valid HMAC key");
    mac.update(&step.to_be_bytes());
    let bytes = mac.finalize().into_bytes();
    let offset = usize::from(bytes[19] & 15);
    let value = u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"));
    format!("{:06}", (value & 0x7fff_ffff) % 1_000_000)
}

pub async fn status(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let token = sessions::session_token(&app, &headers)?;
    let (actor, state) = sessions::account(&app, token).await?;
    if actor.member.is_none() {
        return Err(Failure::missing());
    }
    let policy: Option<bool> = if actor.team_admin() && state.verified {
        Some(app.db.get().await?.query_opt(
            "SELECT require_verified_decisions FROM signing_cloud_security_policies WHERE project=$1",
            &[&actor.workspace.project],
        ).await?.is_some_and(|row| row.get(0)))
    } else {
        None
    };
    Ok(Json(
        json!({"enrolled":state.enrolled, "required":state.required, "verified":state.verified, "workspaceDecisionVerification":policy}),
    ))
}

pub async fn start(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let scope = Scope::authenticate(&app, &headers, true).await?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    scope.lock(&tx).await?;
    let salt = new_id()?;
    let row = tx.query_opt(
        "INSERT INTO signing_cloud_authenticators (project, member_id, salt, enrollment_session)
         VALUES ($1,$2,$3,$4) ON CONFLICT (project,member_id) DO UPDATE
          SET salt = CASE WHEN signing_cloud_authenticators.enrollment_session = $4
                           AND signing_cloud_authenticators.enrollment_expires_at > clock_timestamp()
                          THEN signing_cloud_authenticators.salt ELSE $3 END,
              enrollment_session=$4, enrollment_expires_at=clock_timestamp()+interval '10 minutes'
         WHERE NOT signing_cloud_authenticators.enrolled RETURNING salt",
        &[&scope.project, &scope.member, &salt, &scope.session],
    ).await?.ok_or_else(|| Failure::conflict("authenticator_already_enrolled"))?;
    tx.commit().await?;
    let secret = base32(&factor_secret(&app.link_secret, row.get(0)));
    let name = format!("PressJet:{}", scope.project);
    let mut uri = url::Url::parse("otpauth://totp/").expect("static URL");
    uri.path_segments_mut().expect("valid authority").push(&name);
    uri.query_pairs_mut().append_pair("secret", &secret).append_pair("issuer", "PressJet");
    Ok(Json(json!({"secret":secret, "uri":uri.as_str()})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    code: String,
}

pub async fn verify(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let scope = Scope::authenticate(&app, request.headers(), true).await?;
    let (_, input): (_, Code) = read_body_limited(&app, request, 256).await?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    scope.lock(&tx).await?;
    let row = tx.query_opt(
        "UPDATE signing_cloud_authenticators SET
           attempts=CASE WHEN attempt_window <= clock_timestamp()-interval '5 minutes' THEN 1 ELSE attempts+1 END,
           attempt_window=CASE WHEN attempt_window <= clock_timestamp()-interval '5 minutes'
                              THEN clock_timestamp() ELSE attempt_window END
         WHERE project=$1 AND member_id=$2 AND (enrolled OR
               (enrollment_session=$3 AND enrollment_expires_at > clock_timestamp()))
           AND (attempts < 5 OR attempt_window <= clock_timestamp()-interval '5 minutes')
         RETURNING salt,enrolled,last_step,floor(extract(epoch from clock_timestamp()) / 30)::bigint",
        &[&scope.project, &scope.member, &scope.session],
    ).await?.ok_or_else(|| Failure::new(StatusCode::TOO_MANY_REQUESTS, "authenticator_unavailable"))?;
    let enrolled: bool = row.get(1);
    let now: i64 = row.get(3);
    let last: i64 = row.get(2);
    let mut matched_step = None;
    let consumed = if input.code.len() == 6 && input.code.bytes().all(|byte| byte.is_ascii_digit())
    {
        let secret = factor_secret(&app.link_secret, row.get(0));
        matched_step = (now - 1..=now + 1)
            .filter(|&step| {
                crate::server::same_bytes(totp(&secret[..], step).as_bytes(), input.code.as_bytes())
                    && step > last
            })
            .max();
        matched_step.is_some()
    } else if enrolled && sessions::token_is_well_formed(&input.code) {
        tx.execute(
            "DELETE FROM signing_cloud_recovery_codes WHERE project=$1 AND member_id=$2 AND code_sha=$3",
            &[&scope.project, &scope.member, &digest(input.code.as_bytes())],
        ).await? == 1
    } else {
        false
    };
    if !consumed {
        tx.commit().await?;
        return Err(Failure::new(StatusCode::FORBIDDEN, "invalid_authenticator_code"));
    }
    tx.execute(
        "UPDATE signing_cloud_authenticators
         SET enrolled=true,enrollment_session=NULL,last_step=COALESCE($3,last_step),attempts=0
         WHERE project=$1 AND member_id=$2",
        &[&scope.project, &scope.member, &matched_step],
    )
    .await?;
    tx.execute(
        "UPDATE signing_panel_tokens SET mfa_verified_at=clock_timestamp() WHERE token_sha=$1",
        &[&scope.session],
    )
    .await?;
    let mut recovery_codes = Vec::new();
    if !enrolled {
        for _ in 0..10 {
            let code = new_id()?;
            tx.execute(
                "INSERT INTO signing_cloud_recovery_codes (project,member_id,code_sha) VALUES ($1,$2,$3)",
                &[&scope.project, &scope.member, &digest(code.as_bytes())],
            ).await?;
            recovery_codes.push(code);
        }
        record(&*tx, &scope.project, &format!("member:{}", scope.member), "authenticator_enrolled")
            .await?;
    } else if matched_step.is_none() {
        record(&*tx, &scope.project, &format!("member:{}", scope.member), "recovery_code_used")
            .await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"verified":true, "recoveryCodes":recovery_codes})))
}

pub(super) async fn require_fresh(app: &App, headers: &HeaderMap) -> Result<()> {
    let token = sessions::session_token(app, headers)?;
    let verified: bool = app.db.get().await?.query_one(
        "SELECT EXISTS (SELECT 1 FROM signing_panel_tokens WHERE token_sha=$1 AND kind='session'
          AND expires_at > clock_timestamp() AND mfa_verified_at > clock_timestamp()-interval '5 minutes')",
        &[&digest(token.as_bytes())],
    ).await?.get(0);
    if !verified {
        return Err(Failure::new(StatusCode::FORBIDDEN, "recent_authenticator_required"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Policy {
    require_mfa: bool,
    require_verified_decisions: Option<bool>,
}

pub async fn policy(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let actor = cloud_team::admin(&app, request.headers()).await?;
    if actor.owner().is_some() {
        require_fresh(&app, request.headers()).await?;
    }
    let (_, input): (_, Policy) = read_body_limited(&app, request, 128).await?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let project = &actor.workspace.project;
    tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1, 7721))", &[project]).await?;
    let row = tx.query_one(
        "INSERT INTO signing_cloud_security_policies (project,require_mfa,require_verified_decisions)
         VALUES ($1,$2,COALESCE($3,false)) ON CONFLICT (project) DO UPDATE
         SET require_mfa=$2, require_verified_decisions=COALESCE($3,signing_cloud_security_policies.require_verified_decisions)
         RETURNING require_verified_decisions",
        &[project, &input.require_mfa, &input.require_verified_decisions],
    ).await?;
    record(
        &*tx,
        project,
        &principal(&actor),
        if input.require_mfa { "mfa_required" } else { "mfa_optional" },
    )
    .await?;
    if let Some(required) = input.require_verified_decisions {
        record(
            &*tx,
            project,
            &principal(&actor),
            if required {
                "decision_verification_required"
            } else {
                "decision_verification_optional"
            },
        )
        .await?;
    }
    let verified_decisions: bool = row.get(0);
    tx.commit().await?;
    Ok(Json(json!({"requireMfa":input.require_mfa, "requireVerifiedDecisions":verified_decisions})))
}

#[derive(Deserialize)]
pub struct EventPage {
    #[serde(default)]
    after: i64,
}

pub async fn events(
    State(app): State<Arc<App>>,
    Query(page): Query<EventPage>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = cloud_team::admin(&app, &headers).await?;
    let rows = app.db.get().await?.query(
        "SELECT cursor,actor,kind,target,to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM signing_cloud_security_events WHERE project=$1 AND cursor>$2 ORDER BY cursor LIMIT 101",
        &[&actor.workspace.project, &page.after],
    ).await?;
    let events: Vec<_> = rows.iter().take(100).map(|row| json!({
        "cursor":row.get::<_,i64>(0),"actor":row.get::<_,&str>(1),"kind":row.get::<_,&str>(2),
        "target":row.get::<_,Option<&str>>(3),"occurredAt":row.get::<_,&str>(4),
    })).collect();
    Ok(Json(json!({"events":events,"after":(rows.len()>100).then(|| rows[99].get::<_,i64>(0))})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticator_uses_rfc_6238_time_steps() {
        let secret = b"12345678901234567890";
        assert_eq!(base32(secret), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(totp(secret, 59 / 30), "287082");
        assert_eq!(totp(secret, 1_111_111_109 / 30), "081804");
        assert_eq!(totp(secret, 20_000_000_000 / 30), "353130");
    }
}
