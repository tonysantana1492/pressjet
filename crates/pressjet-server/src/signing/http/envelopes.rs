use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Json;
use axum::extract::{ConnectInfo, Extension, Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use pressjet_engine::SigningField;
use pressjet_engine::envelope::cloud_fields::{
    CloudField, FieldMark, FieldValue, check_cloud_decision, valid_cloud_name,
};
use pressjet_engine::envelope::{
    self, Action, CONSENT_VERSION, DecisionContext, DecisionImages, DecisionInput, check_decision,
    check_recipients,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, assigned_invitation, database, digest, invitation, new_id};
use super::super::{PROXY_SECRET_HEADER, TrustedProxy};
use super::{
    Failure, InvitationOrigin, Result, actor, attachment, cloud, cloud_access, project, read_body,
    service_project, shared, token_sha, tracking_project,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Open {
    revision_id: String,
    pdf_sha256: String,
    recipients: Vec<String>,
    signing_stages: Option<Vec<i32>>,
}

fn routing_stages(input: &Open) -> Result<Vec<Option<i32>>> {
    let count = input.recipients.len();
    let Some(stages) = &input.signing_stages else {
        return Ok(vec![None; count]);
    };
    if stages.len() != count {
        return Err(Failure::invalid("signing_stages_invalid", Value::Null));
    }
    let mut ordered = stages.clone();
    ordered.sort_unstable();
    ordered.dedup();
    if !ordered.iter().copied().eq(1..=ordered.len() as i32) {
        return Err(Failure::invalid("signing_stages_invalid", Value::Null));
    }
    if stages.iter().copied().eq(1..=count as i32) {
        return Ok(vec![None; count]);
    }
    Ok(stages.iter().copied().map(Some).collect())
}

fn stored_fields(value: Value) -> Result<Vec<SigningField>> {
    serde_json::from_value(value).map_err(|_| Failure::internal())
}

pub async fn open(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let sender = service_project(&app, request.headers()).await?;
    let (_, input): (_, Open) = read_body(&app, request).await?;
    // The count and email rules come before the revision lookup, and the role count after the
    // hash check, as the pilot always answered: one signer per recipient cannot mismatch here.
    check_recipients(&input.recipients, input.recipients.len()).map_err(shared)?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let revision = tx
        .query_opt(
            "SELECT pdf_sha, fields FROM signing_revisions WHERE project = $1
                                AND id = $2 AND owner_member_id IS NULL FOR UPDATE",
            &[&sender.project, &input.revision_id],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if revision.get::<_, String>(0) != input.pdf_sha256 {
        return Err(Failure::conflict("revision_hash_mismatch"));
    }
    let fields: Vec<SigningField> = serde_json::from_value(revision.get(1))
        .map_err(|_| Failure::invalid("cloud_fields_required", Value::Null))?;
    let roles: Vec<_> =
        fields.chunk_by(|a, b| a.role == b.role).map(|group| &group[0].role).collect();
    check_recipients(&input.recipients, roles.len()).map_err(shared)?;
    let stages = routing_stages(&input)?;
    let envelope = if let Some(row) = tx
        .query_opt(
            "SELECT id FROM signing_envelopes WHERE project = $1 AND revision_id = $2 AND review_sha IS NULL",
            &[&sender.project, &input.revision_id],
        )
        .await?
    {
        let id: String = row.get(0);
        let (existing_recipients, existing_stages): (Vec<_>, Vec<_>) = tx
            .query(
                "SELECT email, routing_stage FROM signing_participants
                 WHERE envelope_id = $1 ORDER BY position",
                &[&id],
            )
            .await?
            .into_iter()
            .map(|row| (row.get::<_, String>(0), row.get::<_, Option<i32>>(1)))
            .unzip();
        if existing_recipients != input.recipients || existing_stages != stages {
            return Err(Failure::conflict("revision_already_sent"));
        }
        id
    } else {
        let consent = super::agreement_policy::snapshot(&tx, &sender.project, false).await?;
        for address in &input.recipients {
            app.mail_mode.check(address).map_err(Failure::bad)?;
        }
        let envelope = new_id()?;
        tx.execute(
                "INSERT INTO signing_envelopes (id, project, revision_id, notify_by_email, signer_ui, signer_origin, smtp_delivery, custom_consent)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
                &[&envelope, &sender.project, &input.revision_id, &app.mail_mode.enabled(),
                   &sender.signer_ui.as_ref().map(|ui| ui.url.as_str()),
                   &sender.signer_ui.as_ref().map(|ui| ui.origin.as_str()), &app.mail_mode.smtp(), &consent],
            )
            .await?;
        for (index, ((email, role), stage)) in
            input.recipients.iter().zip(roles).zip(stages).enumerate()
        {
            let participant = new_id()?;
            let token_sha = digest(invitation(&app.link_secret, &participant).as_bytes());
            tx.execute(
                "INSERT INTO signing_participants
                    (id, envelope_id, position, email, token_sha, signing_role, routing_stage)
                 VALUES ($1,$2,$3,$4,$5,$6,$7)",
                &[&participant, &envelope, &(index as i32), email, &token_sha, role, &stage],
            )
            .await?;
        }
        database::enqueue_stage_invitations(&tx, &envelope, 1).await?;
        envelope
    };
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"envelopeId": envelope}))))
}

pub async fn status(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let connection = app.db.get().await?;
    // One SQL snapshot keeps the envelope, decisions and active invitations coherent.
    let rows = connection
        .query(
            "SELECT e.status, e.expires_at <= clock_timestamp(), e.revision_id, p.id,
                p.email, p.signing_role, p.decision, a.pdf_sha, a.evidence_sha, e.notify_by_email,
                invitation.status, completion.status, e.signer_ui, turn.unblocked, p.routing_stage,
                e.review_sha, p.participant_kind, p.invitation_nonce,
                CASE WHEN reminder.status = 'queued' AND reminder.attempt = 0 THEN 'scheduled' ELSE reminder.status END,
                COALESCE(a.published_at + interval '7 days' > clock_timestamp(), false), e.sent_by_member_id,
                signing_cloud_invitation_version(e.regulated_records,e.certificate_policy,e.require_verified_decisions,p.recipient_auth),
                to_char(e.expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), e.deadline_version,
                e.reminder_every_minutes, reminder.reminders_sent
         FROM signing_envelopes e JOIN signing_participants p ON p.envelope_id = e.id
         JOIN signing_participant_turns turn ON turn.id = p.id
         LEFT JOIN signing_artifacts a ON a.envelope_id = e.id
         LEFT JOIN signing_notifications invitation ON invitation.participant_id = p.id AND invitation.kind = 'invitation'
         LEFT JOIN signing_notifications completion ON completion.participant_id = p.id AND completion.kind = 'completion'
         LEFT JOIN signing_notifications reminder ON reminder.participant_id = p.id AND reminder.kind = 'reminder'
         WHERE e.id = $1 AND e.project = $2 ORDER BY p.position",
            &[&id, &sender.project],
        )
        .await?;
    let row = rows.first().ok_or_else(Failure::missing)?;
    let mut status: &str = row.get(0);
    if status == "open" && row.get(1) {
        status = "expired";
    }
    let notify_by_email: bool = row.get(9);
    let show_invitations = actor.can_edit() && !super::integration_keys::read_only(&headers);
    let mut invitations = Vec::new();
    let participants: Vec<_> = rows
        .iter()
        .map(|row| {
            let role: &str = row.get(5);
            let decision: Option<Value> = row.get(6);
            let kind: &str = row.get(16);
            let active = if kind == "cc" {
                status == "available" && row.get::<_, bool>(19)
            } else {
                status == "open" && decision.is_none() && row.get::<_, bool>(13)
            };
            if show_invitations && !notify_by_email && active {
                let participant: &str = row.get(3);
                let token =
                    assigned_invitation(&app.link_secret, participant, row.get(17), row.get(21));
                invitations.push(match row.get::<_, Option<&str>>(12) {
                    Some(ui) => json!({"role": role, "url": format!("{ui}#{token}")}),
                    None => json!({"role": role, "path": format!("/sign#{token}")}),
                });
            }
            let mut participant = json!({
                "role": role, "email": row.get::<_, &str>(4), "decision": decision,
                "invitationEmailStatus": row.get::<_, Option<&str>>(10),
                "completionEmailStatus": row.get::<_, Option<&str>>(11),
            });
            if let Some(stage) = row.get::<_, Option<i32>>(14) {
                participant["signingStage"] = json!(stage);
                participant["active"] = json!(active);
            }
            if row.get::<_, Option<&str>>(15).is_some() {
                participant["kind"] = json!(kind);
                participant["active"] = json!(active);
                if let Some(reminder) = row.get::<_, Option<&str>>(18) {
                    participant["reminderEmailStatus"] = json!(if status == "expired"
                        && matches!(reminder, "scheduled" | "queued")
                    {
                        "skipped"
                    } else {
                        reminder
                    });
                }
                if row.get::<_, Option<i32>>(24).is_some() {
                    participant["remindersSent"] =
                        json!(row.get::<_, Option<i32>>(25).unwrap_or(0));
                }
            }
            participant
        })
        .collect();
    let mut response = json!({
        "envelopeId": id, "status": status, "revisionId": row.get::<_, &str>(2),
        "participants": participants, "invitation": invitations.first(), "notifyByEmail": notify_by_email,
        "finalPdfSha256": row.get::<_, Option<&str>>(7),
        "evidenceSha256": row.get::<_, Option<&str>>(8),
    });
    if row.get::<_, Option<i32>>(14).is_some() {
        response["invitations"] = json!(invitations);
    }
    if let Some(review) = row.get::<_, Option<&str>>(15) {
        response["invitations"] = json!(invitations);
        response["reviewSha256"] = json!(review);
        response["documents"] = json!(cloud::documents(&connection, &id, false).await?);
        response["expiresAt"] = json!(row.get::<_, &str>(22));
        response["deadlineVersion"] = json!(row.get::<_, i64>(23));
    }
    if let Some(member) = row.get::<_, Option<&str>>(20) {
        response["sentByMemberId"] = json!(member);
    }
    Ok(Json(response))
}

pub async fn revoke(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let sender = project(&app, &headers).await?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx
        .query_opt(
            "SELECT status FROM signing_envelopes WHERE id = $1 AND project = $2 FOR UPDATE",
            &[&id, &sender.project],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    match row.get::<_, &str>(0) {
        "revoked" => {}
        "open" => {
            let changed = tx
                .execute(
                    "UPDATE signing_envelopes SET status = 'revoked'
                 WHERE id = $1 AND expires_at > clock_timestamp()",
                    &[&id],
                )
                .await?;
            if changed == 0 {
                return Err(Failure::conflict("envelope_expired"));
            }
            database::discard_drawings(&tx, &id).await?;
            database::cloud_event(&tx, &id, "revoked", &json!({})).await?;
            database::cancel_reminders(&tx, &id).await?;
        }
        _ => return Err(Failure::conflict("envelope_closed")),
    }
    tx.commit().await?;
    Ok(Json(json!({"status": "revoked"})))
}

pub async fn view(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let hash = token_sha(&headers)?;
    let mut connection = app.db.get().await?;
    let row = connection.query_opt(
        "SELECT e.status, e.revision_id, r.pdf_sha, r.fields, r.pages, p.signing_role, p.decision, turn.prior_decision
                , e.id, e.review_sha, p.participant_kind, p.delegation_allowed, p.certificate_sha,
                  settings.brand_name, settings.accent, p.expected_name, settings.logo_sha, e.project,
                  e.artifacts_purged_at IS NOT NULL, e.require_verified_decisions, p.regulated_meaning, e.certificate_policy, e.certificate_provider,
                  e.custom_consent,p.id,p.first_viewed_at IS NULL
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_revisions r ON r.id = e.revision_id AND r.project = e.project
         JOIN signing_participant_turns turn ON turn.id = p.id
         LEFT JOIN signing_artifacts a ON a.envelope_id = e.id
         LEFT JOIN signing_cloud_workspace_settings settings ON settings.project = e.project
         WHERE p.token_sha = $1 AND ($2::text IS NULL OR e.signer_origin = $2)
           AND (CASE WHEN e.status = 'available' THEN a.published_at + interval '7 days'
                     ELSE e.expires_at END) > clock_timestamp()
           AND turn.unblocked
           AND (p.participant_kind <> 'cc' OR e.status = 'available')
           AND (p.participant_kind <> 'reader' OR e.status IN ('open','finalizing','available'))",
        &[&hash, &origin],
    ).await?.ok_or_else(Failure::missing)?;
    let role: &str = row.get(5);
    let prior: Option<Value> = row.get(7);
    let state: &str = row.get(0);
    let decision: Option<Value> = row.get(6);
    let prior = prior.map(|value| {
        json!({
            "receiptId": value["receiptId"], "name": value["name"], "role": value["role"],
        })
    });
    let (version, consent) = super::agreement_policy::consent(row.get(10), row.get(23));
    let mut response = json!({
        "status": state, "revisionId": row.get::<_, &str>(1), "pdfSha256": row.get::<_, &str>(2),
        "fields": row.get::<_, Value>(3), "pages": row.get::<_, Value>(4),
        "role": role, "decision": decision, "priorAcceptance": prior,
        "consentVersion": version, "consent": consent,
    });
    if let Some(review) = row.get::<_, Option<&str>>(9) {
        let id: &str = row.get(8);
        let kind: &str = row.get(10);
        let mut documents = cloud::documents(&connection, id, true).await?;
        let only_owned = |fields: &mut Value| {
            if let Some(fields) = fields.as_array_mut() {
                fields.retain(|field| field["role"] == role);
            }
        };
        for document in &mut documents {
            only_owned(&mut document["fields"]);
        }
        only_owned(&mut response["fields"]);
        response["documents"] = json!(documents);
        response["revisionId"] = json!(id);
        response["pdfSha256"] = json!(review);
        response["kind"] = json!(kind);
        if let Some(purpose) = row.get::<_, Option<&str>>(20) {
            response["regulatedRecords"] = json!(true);
            response["signatureMeaning"] = json!(purpose);
        }
        if let Some(policy) = row.get::<_, Option<&str>>(21) {
            response["certificatePolicy"] = json!(policy);
            if row.get::<_, Option<&str>>(22) == Some(super::hosted_signature::PROVIDER) {
                response["hostedCertificate"] = json!(true);
            }
        }
        if row.get::<_, bool>(19) && matches!(kind, "signer" | "approver" | "witness") {
            response["verifyDecision"] = json!(true);
        }
        if row.get::<_, bool>(18) {
            response["artifactsExpired"] = json!(true);
        }
        if let Some(name) = row.get::<_, Option<&str>>(15) {
            response["expectedName"] = json!(name);
        }
        let brand = row.get::<_, Option<&str>>(13).filter(|name| !name.is_empty());
        let logo = row.get::<_, Option<&str>>(16);
        if brand.is_some() || logo.is_some() {
            response["brand"] = json!({"name":brand.unwrap_or("PressJet Sign"),"accent":row.get::<_, Option<&str>>(14)});
            if let Some(hash) = logo {
                response["brand"]["logoUrl"] =
                    json!(super::workspace_settings::logo_url(row.get(17), hash));
            }
        }
        if let Some(certificate) = row.get::<_, Option<&str>>(12) {
            response["certificateSha256"] = json!(certificate);
            let methods =
                super::csc_authorization::methods(&app, row.get(17), certificate, row.get(22));
            if !methods.is_empty() {
                response["remoteCertificates"] = json!(methods);
            }
        }
        if state == "open" && response["decision"].is_null() && row.get::<_, bool>(11) {
            response["delegationAllowed"] = json!(true);
        }
        if matches!(kind, "reader" | "cc") {
            response["priorAcceptance"] = Value::Null;
            response["consentVersion"] = Value::Null;
            response["consent"] = Value::Null;
        }
        if state == "open" && row.get::<_, bool>(25) {
            let tx = connection.transaction().await?;
            let open=tx.query_opt(
                "SELECT id FROM signing_envelopes WHERE id=$1 AND status='open' AND expires_at>clock_timestamp() FOR UPDATE",
                &[&id],
            ).await?.is_some();
            let participant: &str = row.get(24);
            if open
                && tx
                    .execute(
                        "UPDATE signing_participants SET first_viewed_at=clock_timestamp()
                  WHERE id=$1 AND token_sha=$2 AND first_viewed_at IS NULL",
                        &[&participant, &hash],
                    )
                    .await?
                    == 1
            {
                database::cloud_event(
                    &tx,
                    id,
                    "viewed",
                    &json!({"participantId":participant,"role":role}),
                )
                .await?;
            }
            tx.commit().await?;
        }
    }
    Ok(Json(response))
}

fn accepted_values(
    fields: &[(usize, CloudField)],
    submitted: Vec<FieldValue>,
    signer: &str,
    accepted_at: &str,
) -> Result<Vec<FieldValue>> {
    let invalid = || Failure::invalid("unassigned_field_value", Value::Null);
    let mut remaining = HashMap::new();
    for item in submitted {
        if remaining.insert((item.document, item.anchor_id), item.value).is_some() {
            return Err(Failure::invalid("duplicate_field_value", Value::Null));
        }
    }
    let mut accepted = Vec::new();
    for (position, field) in fields.iter().filter(|(_, field)| field.mark.signature().is_none()) {
        let key = (*position, field.anchor_id.clone());
        let supplied = remaining.remove(&key);
        if supplied.is_some() && field.mark.automatic() {
            return Err(invalid());
        }
        let value = match field.mark {
            FieldMark::SignerName => Some(json!(signer)),
            FieldMark::SignedDate => {
                Some(json!(accepted_at.get(..10).ok_or_else(Failure::internal)?))
            }
            _ => supplied,
        };
        let details = || json!({"document": position, "anchorId": field.anchor_id});
        if let Some(value) = value {
            field.print_value(&value).map_err(|code| Failure::invalid(code, details()))?;
            accepted.push(FieldValue {
                document: *position,
                anchor_id: field.anchor_id.clone(),
                value,
            });
        } else if field.required {
            return Err(Failure::invalid("missing_field_value", details()));
        }
    }
    if remaining.is_empty() { Ok(accepted) } else { Err(invalid()) }
}

/// The address recorded as the signer's, and where it came from. A forwarded address counts only
/// when the request also carries the proxy's shared secret; a loopback peer has no address of its
/// own, so without that proof nothing is recorded.
pub(super) fn client_ip(
    peer: IpAddr,
    trusted_proxy: Option<&TrustedProxy>,
    headers: &HeaderMap,
) -> Option<(IpAddr, &'static str)> {
    if trusted_proxy.is_none_or(|proxy| proxy.ip != peer) {
        return (!peer.to_canonical().is_loopback()).then_some((peer, "connection"));
    }
    let proxy = trusted_proxy?;
    let mut secrets = headers.get_all(PROXY_SECRET_HEADER).iter();
    let secret = secrets.next()?;
    if secrets.next().is_some() || !crate::server::same_bytes(secret.as_bytes(), &proxy.secret) {
        return None;
    }
    // The trusted proxy replaces X-Real-IP with one address. Never accept a client-supplied chain.
    let mut values = headers.get_all("x-real-ip").iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    value.parse().ok().map(|ip| (ip, "trusted-proxy"))
}

/// The `User-Agent` header a receipt records: none when the header is missing or not visible
/// ASCII, otherwise the module's rule.
fn reported_user_agent(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .and_then(envelope::reported_user_agent)
}

pub async fn decide(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Result<Json<Value>> {
    let hash = token_sha(request.headers())?;
    let address = client_ip(peer.ip(), app.trusted_proxy.as_ref(), request.headers());
    let user_agent = reported_user_agent(request.headers()).map(str::to_owned);
    let access = request
        .headers()
        .get("x-pressjet-access")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let panel_session = super::sessions::session_token(&app, request.headers())
        .ok()
        .map(|token| digest(token.as_bytes()));
    let eid_browser = super::eid_identity::browser(&app, request.headers()).ok();
    let hosted_browser = super::hosted_signature::browser_for_decision(&app, request.headers());
    let (body, mut value): (_, Value) = read_body(&app, request).await?;
    let members = value.as_object_mut().ok_or_else(|| Failure::bad("invalid_json"))?;
    let reason = members.remove("reason");
    let drawing = members
        .remove("signatureDrawing")
        .map(serde_json::from_value::<envelope::cloud_fields::SignatureDrawing>)
        .transpose()
        .map_err(|_| Failure::bad("invalid_signature_drawing"))?;
    if drawing.as_ref().is_some_and(|drawing| !drawing.valid()) {
        return Err(Failure::bad("invalid_signature_drawing"));
    }
    let certificate = members
        .remove("certificateSignature")
        .map(serde_json::from_value::<super::personal::Submission>)
        .transpose()
        .map_err(|_| Failure::bad("invalid_certificate_signature"))?;
    let hosted_id = members
        .remove("hostedSignatureId")
        .map(serde_json::from_value::<String>)
        .transpose()
        .map_err(|_| Failure::bad("invalid_certificate_signature"))?;
    let submitted = members
        .remove("fieldValues")
        .map(serde_json::from_value::<Vec<FieldValue>>)
        .transpose()
        .map_err(|_| Failure::bad("invalid_field_values"))?;
    if submitted.as_ref().is_some_and(|values| values.len() > envelope::MAX_SIGNING_MARKS) {
        return Err(Failure::bad("invalid_field_values"));
    }
    let meaning = members
        .remove("signatureMeaning")
        .map(serde_json::from_value::<String>)
        .transpose()
        .map_err(|_| Failure::bad("invalid_signature_meaning"))?;
    let input: DecisionInput = if reason.is_some()
        || submitted.is_some()
        || certificate.is_some()
        || drawing.is_some()
        || meaning.is_some()
        || hosted_id.is_some()
    {
        serde_json::from_value(value)
    } else {
        serde_json::from_slice(&body)
    }
    .map_err(|_| Failure::bad("invalid_json"))?;
    let body_sha = digest(&body);
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let envelope = tx
        .query_opt(
            "SELECT e.id, e.status, r.id, r.pdf_sha, r.fields, e.review_sha, e.project, e.require_verified_decisions, e.regulated_records,e.custom_consent,e.certificate_provider
         FROM signing_envelopes e JOIN signing_participants p ON p.envelope_id = e.id
         JOIN signing_revisions r ON r.id = e.revision_id AND r.project = e.project
         WHERE p.token_sha = $1 AND ($2::text IS NULL OR e.signer_origin = $2)
           AND e.expires_at > clock_timestamp() FOR UPDATE OF e",
            &[&hash, &origin],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    let id: &str = envelope.get(0);
    let review: Option<&str> = envelope.get(5);
    if review.is_none() && (reason.is_some() || submitted.is_some()) {
        return Err(Failure::bad("invalid_json"));
    }
    let participant = tx
        .query_opt(
            "SELECT p.id, turn.stage, p.email, p.decision, p.request_sha, p.signing_role,
                    CASE WHEN turn.unblocked THEN turn.prior_decision END, p.participant_kind, p.recipient_auth,
                    CASE WHEN c.verified_at + interval '20 minutes' > clock_timestamp() THEN c.nonce END,
                    p.certificate_sha, p.expected_name,
                    CASE WHEN c.verified_at + interval '5 minutes' > clock_timestamp() THEN c.decision_sha END, p.regulated_meaning, p.regulated_member_id
             FROM signing_participants p
             JOIN signing_participant_turns turn ON turn.id = p.id
             LEFT JOIN signing_otp_challenges c ON c.participant_id = p.id
             WHERE p.envelope_id = $1 AND p.token_sha = $2",
            &[&id, &hash],
        )
        .await?.ok_or_else(Failure::missing)?;
    let kind: &str = participant.get(7);
    if matches!(kind, "reader" | "cc") {
        return Err(Failure::new(StatusCode::FORBIDDEN, "recipient_read_only"));
    }
    let access_method: &str = participant.get(8);
    let authenticated = access_method != "link";
    let eid_identity = if access_method == "eid_easy" {
        let browser = eid_browser
            .as_deref()
            .ok_or_else(|| Failure::new(StatusCode::FORBIDDEN, "access_challenge_required"))?;
        super::eid_identity::verified(&tx, participant.get(0), &hash, browser).await?
    } else {
        None
    };
    let access_nonce = if access_method == "eid_easy" {
        eid_identity.as_ref().map(|proof| proof.get::<_, &str>(0))
    } else {
        participant.get(9)
    };
    if authenticated
        && !cloud_access::proof_matches(&app, participant.get(0), access_nonce, access.as_deref())
    {
        return Err(Failure::new(StatusCode::FORBIDDEN, "access_challenge_required"));
    }
    if let Some(receipt) = participant.get::<_, Option<Value>>(3) {
        if participant.get::<_, Option<&str>>(4) == Some(body_sha.as_str()) {
            return Ok(Json(receipt));
        }
        return Err(Failure::conflict("decision_already_recorded"));
    }
    if envelope.get::<_, &str>(1) != "open" {
        return Err(Failure::conflict("envelope_closed"));
    }
    let stage: i32 = participant.get(1);
    let previous: Option<Value> = participant.get(6);
    let prior = previous
        .as_ref()
        .filter(|decision| decision["action"] == "accept")
        .and_then(|decision| decision["receiptId"].as_str());
    let role: &str = participant.get(5);
    let stamps = matches!(kind, "signer" | "witness");
    let pinned = participant.get::<_, Option<&str>>(10).is_some();
    let hosted = envelope.get::<_, Option<&str>>(10) == Some(super::hosted_signature::PROVIDER);
    let name = input.name.as_deref();
    let initials = input.initials.as_deref();
    let accept = input.action == Action::Accept;
    let regulated: bool = envelope.get(8);
    let expected_meaning = match (accept, kind, participant.get::<_, Option<&str>>(13)) {
        (false, _, _) => "decline",
        (_, _, Some(purpose)) => purpose,
        (true, "approver", _) => "approval",
        (true, "witness", _) => "witness",
        (true, _, _) => "signature",
    };
    let verified_decision = regulated || envelope.get::<_, bool>(7);
    if verified_decision && meaning.as_deref() != Some(expected_meaning) {
        return Err(Failure::bad("invalid_signature_meaning"));
    }
    if regulated {
        let session = panel_session.as_deref().ok_or_else(|| {
            Failure::new(StatusCode::FORBIDDEN, "regulated_signer_session_required")
        })?;
        if !super::regulated::proof(&tx, envelope.get(6), participant.get(0), session, &body_sha)
            .await?
        {
            return Err(Failure(
                StatusCode::FORBIDDEN,
                "regulated_authenticator_required",
                json!({"decisionSha256":body_sha}),
            ));
        }
    } else if verified_decision
        && (if access_method == "eid_easy" {
            eid_identity.as_ref().and_then(|proof| proof.get::<_, Option<&str>>(1))
        } else {
            participant.get::<_, Option<&str>>(12)
        }) != Some(&body_sha)
    {
        return Err(Failure(
            StatusCode::FORBIDDEN,
            "decision_challenge_required",
            json!({"method":access_method, "decisionSha256":body_sha}),
        ));
    }
    if accept
        && participant.get::<_, Option<&str>>(11).is_some_and(|expected| name != Some(expected))
    {
        return Err(Failure::invalid("recipient_name_mismatch", Value::Null));
    }
    if submitted.is_some() && (!accept || !stamps) {
        return Err(Failure::invalid("unassigned_field_value", Value::Null));
    }
    let cloud_fields = if accept && stamps && review.is_some() {
        cloud::signer_fields(&tx, id, role).await?
    } else {
        Vec::new()
    };
    // Only an acceptance reads the fields. The stored-fields parse and the no-own-fields guard run
    // first on purpose: only data the pilot wrote can reach them, and a signer with none of
    // their own is the pilot's internal error, which the shared rules leave to the caller.
    if drawing.is_some()
        && (!accept
            || !stamps
            || review.is_none()
            || pinned
            || hosted
            || !cloud_fields.iter().any(|(_, field)| field.mark == FieldMark::Signature))
    {
        return Err(Failure::bad("unexpected_signature_drawing"));
    }
    let check_cloud_decision = if drawing.is_some() {
        envelope::cloud_fields::check_drawn_cloud_decision
    } else {
        check_cloud_decision
    };
    let fields = match (accept && stamps, review) {
        (true, Some(_)) => cloud_fields
            .iter()
            .filter_map(|(_, field)| field.mark.signature().map(|mark| field.geometry(mark)))
            .collect(),
        (true, None) => stored_fields(envelope.get(4))?,
        _ => Vec::new(),
    };
    if accept && stamps && !fields.iter().any(|field| field.role == role) {
        return Err(Failure::internal());
    }
    let context = DecisionContext {
        fields: &fields,
        role,
        revision_id: if review.is_some() { id } else { envelope.get(2) },
        pdf_sha256: review.unwrap_or_else(|| envelope.get(3)),
        position: usize::try_from(stage - 1).map_err(|_| Failure::internal())?,
        prior_acceptance_id: prior,
    };
    let (consent_version, consent) = super::agreement_policy::consent(kind, envelope.get(9));
    let check = match (accept, consent_version.as_str()) {
        (true, version) if version != CONSENT_VERSION => {
            let mut decision = input.clone();
            decision.consent_version = (input.consent_version.as_deref() == Some(version))
                .then(|| CONSENT_VERSION.to_owned());
            std::borrow::Cow::Owned(decision)
        }
        _ => std::borrow::Cow::Borrowed(&input),
    };
    if review.is_some() {
        check_cloud_decision(&context, &check).map_err(shared)?;
        if accept && !stamps && !name.is_some_and(valid_cloud_name) {
            return Err(shared(envelope::EnvelopeError::SignatureNameInvalid));
        }
    } else {
        check_decision(&context, &check, &DecisionImages::default()).map_err(shared)?;
    }
    let reason = match reason.as_ref() {
        Some(Value::String(text))
            if !accept
                && !text.trim().is_empty()
                && text.chars().count() <= 512
                && !text.chars().any(char::is_control) =>
        {
            Some(text.trim())
        }
        None if accept || kind != "approver" => None,
        _ => return Err(Failure::invalid("invalid_decline_reason", Value::Null)),
    };
    let existing: &str = participant.get(0);
    let now = tx.query_one(
        "SELECT to_char(moment AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), moment < expires_at
         FROM signing_envelopes CROSS JOIN (SELECT clock_timestamp() AS moment) t WHERE id = $1",
        &[&id],
    ).await?;
    if !now.get::<_, bool>(1) {
        return Err(Failure::conflict("envelope_expired"));
    }
    let accepted_at: &str = now.get(0);
    let field_values = accepted_values(
        &cloud_fields,
        submitted.unwrap_or_default(),
        name.unwrap_or_default(),
        accepted_at,
    )?;
    if hosted_id.is_some() && !(hosted && accept && certificate.is_none()) {
        return Err(Failure::bad("unexpected_certificate_signature"));
    }
    let signed = if hosted && accept {
        let id = hosted_id
            .as_deref()
            .filter(|id| super::sessions::token_is_well_formed(id))
            .ok_or_else(|| Failure::conflict("certificate_signature_required"))?;
        let browser = hosted_browser.as_deref().ok_or_else(Failure::missing)?;
        Some(
            super::hosted_signature::complete(
                &tx,
                existing,
                id,
                browser,
                name.ok_or_else(Failure::internal)?,
            )
            .await?,
        )
    } else {
        match (pinned && accept, certificate) {
            (true, Some(submission)) => Some(
                super::personal::complete(
                    &app,
                    &tx,
                    envelope.get(6),
                    existing,
                    name.ok_or_else(Failure::internal)?,
                    submission,
                )
                .await?,
            ),
            (true, None) => return Err(Failure::conflict("certificate_signature_required")),
            (false, Some(_)) => return Err(Failure::bad("unexpected_certificate_signature")),
            (false, None) => None,
        }
    };
    let mut receipt = json!({
        "receiptId": new_id()?, "role": role, "action": if accept {"accept"} else {"decline"},
        "envelopeId": id, "revisionId": input.revision_id, "pdfSha256": input.pdf_sha256,
        "name": name, "email": participant.get::<_, &str>(2), "participantId": existing,
        "accessMethod": match access_method { "email_otp" => "invitation-link+email-otp", "external_code" => "invitation-link+external-code",
            "eid_easy" => "invitation-link+eid-easy", _ => "invitation-link" },
        "consentVersion": input.consent_version,
        "consent": accept.then_some(consent),
        "priorAcceptanceId": prior, "acceptedAt": accepted_at,
    });
    if let Some(identity) = &eid_identity {
        receipt["identityMethod"] = json!(identity.get::<_, &str>(2));
    }
    if regulated {
        receipt["accessMethod"] = json!("invitation-link+confirmed-account+authenticator");
        receipt["confirmedMemberId"] = json!(participant.get::<_, Option<&str>>(14));
        receipt["regulatedRecords"] = json!(true);
        tx.execute(
            "DELETE FROM signing_cloud_regulated_proofs WHERE participant_id=$1",
            &[&existing],
        )
        .await?;
    }
    if verified_decision {
        receipt["signatureMeaning"] = json!(expected_meaning);
        receipt["verifiedDecisionSha256"] = json!(body_sha);
    }
    if review.is_some() {
        receipt["kind"] = json!(kind);
        receipt["signingStage"] = json!(stage);
        if let Some(reason) = reason {
            receipt["reason"] = json!(reason);
        }
    }
    if accept {
        if let Some(signature) = signed {
            receipt["certificate"] = signature;
        }
        if !field_values.is_empty() {
            receipt["fieldValues"] = json!(field_values);
        }
        if let Some(initials) = initials {
            receipt["initials"] = json!(initials);
        }
        receipt["ipAddress"] = json!(address.map(|(ip, _)| ip));
        receipt["ipAddressSource"] = json!(address.map_or("unavailable", |(_, source)| source));
        receipt["userAgent"] = json!(user_agent);
    }
    let drawing = drawing.map(|drawing| json!(drawing));
    if let Some(drawing) = &drawing {
        receipt["signatureDrawingSha256"] = json!(digest(drawing.to_string().as_bytes()));
    }
    tx.execute(
        "UPDATE signing_participants SET decision = $1, request_sha = $2, signature_drawing = $4 WHERE id = $3",
        &[&receipt, &body_sha, &existing, &drawing],
    )
    .await?;
    if review.is_some() {
        tx.execute(
            "UPDATE signing_notifications SET status = 'skipped' WHERE participant_id = $1
             AND kind = 'reminder' AND status = 'queued'",
            &[&existing],
        )
        .await?;
        database::cloud_event(&tx, id, if accept { "accepted" } else { "declined" }, &receipt)
            .await?;
    }
    if !accept {
        tx.execute("UPDATE signing_envelopes SET status = 'declined' WHERE id = $1", &[&id])
            .await?;
        database::discard_drawings(&tx, id).await?;
        database::cancel_reminders(&tx, id).await?;
    } else {
        // The envelope lock serializes decisions, advancing each stage and queuing the close once.
        let pending_stage: Option<i32> = tx
            .query_one(
                "SELECT min(COALESCE(routing_stage, position + 1)) FROM signing_participants
                 WHERE envelope_id = $1 AND decision IS NULL
                   AND participant_kind IN ('signer', 'approver', 'witness')",
                &[&id],
            )
            .await?
            .get(0);
        match pending_stage {
            Some(next) if next > stage => {
                database::enqueue_stage_invitations(&tx, id, next).await?
            }
            Some(_) => {}
            None => {
                tx.execute(
                    "UPDATE signing_envelopes SET status = 'finalizing' WHERE id = $1",
                    &[&id],
                )
                .await?;
                tx.execute("INSERT INTO signing_close_jobs (envelope_id) VALUES ($1)", &[&id])
                    .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(Json(receipt))
}

pub async fn sender_artifact(
    State(app): State<Arc<App>>,
    Path((id, kind)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response> {
    let sender = tracking_project(&app, &headers).await?;
    let (columns, filename, media) = final_artifact(&kind)?;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            &format!(
        "SELECT {columns} FROM signing_artifacts a JOIN signing_envelopes e ON e.id = a.envelope_id
         WHERE e.id = $1 AND e.project = $2 AND e.status = 'available'
           AND ($3 <> 'certificate' OR a.certificate IS NOT NULL)"
    ),
            &[&id, &sender.project, &kind],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    attachment(row.get(0), &row.get::<_, String>(1), filename, media)
}

pub async fn participant_artifact(
    State(app): State<Arc<App>>,
    Path(kind): Path<String>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    headers: HeaderMap,
) -> Result<Response> {
    let hash = token_sha(&headers)?;
    let connection = app.db.get().await?;
    if kind == "original" {
        let row = connection
            .query_opt(
                "SELECT r.pdf, r.pdf_sha FROM signing_participants p
             JOIN signing_envelopes e ON e.id = p.envelope_id
             JOIN signing_revisions r ON r.id = e.revision_id AND r.project = e.project
             JOIN signing_participant_turns turn ON turn.id = p.id
             LEFT JOIN signing_artifacts a ON a.envelope_id = e.id
             WHERE p.token_sha = $1 AND ($2::text IS NULL OR e.signer_origin = $2)
               AND (CASE WHEN e.status = 'available' THEN a.published_at + interval '7 days'
                         ELSE e.expires_at END) > clock_timestamp()
               AND e.status IN ('open','finalizing','available')
               AND turn.unblocked AND p.participant_kind <> 'cc'",
                &[&hash, &origin],
            )
            .await?
            .ok_or_else(Failure::missing)?;
        return attachment(
            row.get(0),
            &row.get::<_, String>(1),
            "inline; filename=agreement.pdf",
            "application/pdf",
        );
    }
    let (columns, filename, media) = final_artifact(&kind)?;
    let row = connection
        .query_opt(
            &format!(
        "SELECT {columns} FROM signing_artifacts a JOIN signing_envelopes e ON e.id = a.envelope_id
         JOIN signing_participants p ON p.envelope_id = e.id
         WHERE p.token_sha = $1 AND ($2::text IS NULL OR e.signer_origin = $2)
           AND e.status = 'available'
           AND (p.decision->>'action' = 'accept' OR ($3 = 'pdf' AND p.participant_kind IN ('reader', 'cc')))
           AND a.published_at + interval '7 days' > clock_timestamp()
           AND ($3 <> 'certificate' OR a.certificate IS NOT NULL)"
    ),
            &[&hash, &origin, &kind],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    attachment(row.get(0), &row.get::<_, String>(1), filename, media)
}

fn final_artifact(kind: &str) -> Result<(&'static str, &'static str, &'static str)> {
    match kind {
        "pdf" => {
            Ok(("a.pdf, a.pdf_sha", "attachment; filename=signed-agreement.pdf", "application/pdf"))
        }
        "evidence" => Ok((
            "a.evidence, a.evidence_sha",
            "attachment; filename=signing-evidence.p7m",
            "application/pkcs7-mime",
        )),
        "certificate" => Ok((
            "a.certificate, a.certificate_sha",
            "attachment; filename=completion-certificate.pdf",
            "application/pdf",
        )),
        _ => Err(Failure::missing()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn proxy(ip: &str) -> TrustedProxy {
        TrustedProxy { ip: ip.parse().unwrap(), secret: SECRET.as_bytes().to_vec() }
    }

    fn forwarded(address: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-pressjet-proxy-secret", HeaderValue::from_static(SECRET));
        headers.insert("x-real-ip", HeaderValue::from_static(address));
        headers
    }

    #[test]
    fn client_ip_accepts_only_a_single_address_from_the_configured_proxy() {
        let direct = "127.0.0.1".parse().unwrap();
        let trusted = proxy("127.0.0.2");
        let peer = trusted.ip;
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("198.51.100.1"));
        headers.insert("x-pressjet-proxy-secret", HeaderValue::from_static(SECRET));
        assert_eq!(client_ip(peer, Some(&trusted), &headers), None);
        let mut headers = forwarded("2001:db8::42");
        assert_eq!(client_ip(direct, Some(&trusted), &headers), None);
        assert_eq!(
            client_ip(peer, Some(&trusted), &headers),
            Some(("2001:db8::42".parse().unwrap(), "trusted-proxy"))
        );
        headers.append("x-real-ip", HeaderValue::from_static("198.51.100.2"));
        assert_eq!(client_ip(peer, Some(&trusted), &headers), None);
        headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.1, 198.51.100.2"));
        assert_eq!(client_ip(peer, Some(&trusted), &headers), None);
    }

    #[test]
    fn loopback_without_a_proxy_records_no_address() {
        let headers = forwarded("2001:db8::42");
        for peer in ["127.0.0.1", "127.0.0.2", "::1"] {
            assert_eq!(client_ip(peer.parse().unwrap(), None, &headers), None, "{peer}");
        }
        // A peer with an address of its own is still recorded as the connection.
        let remote: IpAddr = "198.51.100.7".parse().unwrap();
        assert_eq!(client_ip(remote, None, &headers), Some((remote, "connection")));
        assert_eq!(
            client_ip(remote, Some(&proxy("127.0.0.2")), &headers),
            Some((remote, "connection"))
        );
    }

    #[test]
    fn a_forwarded_address_without_the_proxy_secret_is_ignored() {
        let trusted = proxy("127.0.0.2");
        let mut headers = forwarded("2001:db8::42");
        assert!(client_ip(trusted.ip, Some(&trusted), &headers).is_some());

        headers.remove("x-pressjet-proxy-secret");
        assert_eq!(client_ip(trusted.ip, Some(&trusted), &headers), None);
        headers.insert("x-pressjet-proxy-secret", HeaderValue::from_static("wrong"));
        assert_eq!(client_ip(trusted.ip, Some(&trusted), &headers), None);
        headers.insert(
            "x-pressjet-proxy-secret",
            HeaderValue::from_static("0123456789abcdef0123456789abcdeX"),
        );
        assert_eq!(client_ip(trusted.ip, Some(&trusted), &headers), None);

        // The correct secret first, then a second copy of the header, correct or not.
        for second in [SECRET, "wrong"] {
            headers.insert("x-pressjet-proxy-secret", HeaderValue::from_static(SECRET));
            assert!(client_ip(trusted.ip, Some(&trusted), &headers).is_some());
            headers.append("x-pressjet-proxy-secret", HeaderValue::from_static(second));
            assert_eq!(client_ip(trusted.ip, Some(&trusted), &headers), None, "{second}");
        }
    }

    #[test]
    fn reported_user_agent_omits_missing_empty_and_oversized_values() {
        let mut headers = HeaderMap::new();
        assert_eq!(reported_user_agent(&headers), None);
        headers.insert(header::USER_AGENT, HeaderValue::from_static(" "));
        assert_eq!(reported_user_agent(&headers), None);
        headers.insert(header::USER_AGENT, HeaderValue::from_str(&"a".repeat(513)).unwrap());
        assert_eq!(reported_user_agent(&headers), None);
        let longest = "a".repeat(envelope::MAX_USER_AGENT_BYTES);
        headers
            .insert(header::USER_AGENT, HeaderValue::from_str(&format!("\t{longest} ")).unwrap());
        assert_eq!(reported_user_agent(&headers), Some(longest.as_str()));
        headers.insert(header::USER_AGENT, HeaderValue::from_bytes(b"caf\xc3\xa9").unwrap());
        assert_eq!(reported_user_agent(&headers), None);
        headers.insert(header::USER_AGENT, HeaderValue::from_static("Mozilla/5.0 TestBrowser/1"));
        assert_eq!(reported_user_agent(&headers), Some("Mozilla/5.0 TestBrowser/1"));
    }
}
