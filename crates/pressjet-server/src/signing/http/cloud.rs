use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use base64::{Engine, engine::general_purpose::STANDARD};
use deadpool_postgres::GenericClient;
use pressjet_engine::MAX_CLOUD_PDF_BYTES;
use pressjet_engine::Operation;
use pressjet_engine::envelope::cloud_fields::{CloudField, FieldMark};
use pressjet_engine::envelope::{MAX_SIGNING_MARKS, check_recipients};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, Project, database, digest, mail, new_id, unbundle, worker_job};
use super::{
    Actor, Failure, InvitationOrigin, Result, actor, attachment, cloud_access, editing_actor,
    idempotency_key, project, read_body, read_body_limited, shared, token_sha, tracking_project,
};

const MAX_DOCUMENTS: usize = 16;
pub(super) const MAX_RECIPIENTS: usize = 128;
const MAX_PACKET_BYTES: usize = 32 * 1024 * 1024;
const MAX_UPLOAD_BODY: usize = MAX_CLOUD_PDF_BYTES.div_ceil(3) * 4 + 512 * 1024;
pub(super) const APPROVAL_CONSENT: &str =
    "I have reviewed these documents and approve this agreement proceeding to the next stage.";
pub(super) const APPROVAL_CONSENT_VERSION: &str = "pressjet-approval-en-v1";
const WITNESS_CONSENT: &str = "I have reviewed this agreement and attest that the preceding signers completed their recorded signing steps. I agree to sign electronically as a witness.";
const WITNESS_CONSENT_VERSION: &str = "pressjet-witness-en-v1";

pub(super) fn decision_consent(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "approver" => (APPROVAL_CONSENT_VERSION, APPROVAL_CONSENT),
        "witness" => (WITNESS_CONSENT_VERSION, WITNESS_CONSENT),
        _ => (pressjet_engine::envelope::CONSENT_VERSION, pressjet_engine::envelope::CONSENT),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Upload {
    pdf: String,
    fields: Vec<CloudField>,
}

pub(super) fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_:".contains(&byte))
}

pub async fn upload(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let intent = idempotency_key(request.headers())?;
    let (body, input): (_, Upload) = read_body_limited(&app, request, MAX_UPLOAD_BODY).await?;
    if input.pdf.is_empty() || !valid_fields(&input.fields) {
        return Err(Failure::bad("invalid_upload"));
    }
    let body_sha = digest(&body);
    prepare_upload(&app, &actor, &format!("upload:{intent}"), &body_sha, body).await
}

fn valid_fields(fields: &[CloudField]) -> bool {
    fields.len() <= MAX_SIGNING_MARKS
        && fields.iter().all(|field| {
            identifier(&field.role) && identifier(&field.anchor_id) && field.valid_definition()
        })
}

async fn prepare_upload(
    app: &App,
    actor: &Actor<'_>,
    intent: &str,
    body_sha: &str,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>)> {
    let scope = &actor.workspace.project;
    let operation = actor.namespace("cloud-upload");
    let lookup = "SELECT body_sha, receipt FROM signing_requests
                  WHERE project = $1 AND operation = $3 AND intent = $2";
    if let Some(row) = app.db.get().await?.query_opt(lookup, &[&scope, &intent, &operation]).await?
    {
        return super::revisions::receipt(row, body_sha);
    }
    let output = worker_job(&app.renderer, Operation::PrepareSigning, scope, false, body)
        .await
        .map_err(|failure| {
            if [400, 422].contains(&failure.status) {
                Failure::invalid("invalid_signing_pdf", json!(failure.detail.as_deref()))
            } else {
                Failure::new(
                    StatusCode::from_u16(failure.status)
                        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    failure.code,
                )
            }
        })?;
    let (metadata, pdf) = unbundle(output).ok_or_else(Failure::internal)?;
    let metadata: Value = serde_json::from_slice(&metadata).map_err(|_| Failure::internal())?;
    if !pdf.starts_with(b"%PDF-") || pdf.len() > MAX_CLOUD_PDF_BYTES {
        return Err(Failure::invalid("invalid_signing_pdf", Value::Null));
    }
    let id = new_id()?;
    let sha = digest(&pdf);
    let mut reply = json!({"revisionId": id, "pdfSha256": sha, "pdfUrl": format!("/cloud/v1/documents/{id}/pdf"),
        "pages": metadata["pages"], "fields": metadata["fields"]});
    if metadata["formFlattened"] == true {
        reply["formFlattened"] = json!(true);
    }
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    lock_intent(&tx, &operation, scope, intent).await?;
    if let Some(row) = tx.query_opt(lookup, &[&scope, &intent, &operation]).await? {
        return super::revisions::receipt(row, body_sha);
    }
    tx.execute(
        "INSERT INTO signing_revisions (id, project, template_id, template_sha, pdf_sha, pdf, pages, fields, owner_member_id)
         VALUES ($1,$2,'','',$3,$4,$5,$6,$7)",
        &[&id, &scope, &sha, &pdf.as_ref(), &metadata["pages"], &metadata["fields"], &actor.owner()],
    ).await?;
    tx.execute(
        "INSERT INTO signing_requests (project, operation, intent, body_sha, revision_id, receipt)
         VALUES ($1,$6,$2,$3,$4,$5)",
        &[&scope, &intent, &body_sha, &id, &reply, &operation],
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(reply)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldRevision {
    fields: Vec<CloudField>,
}

pub async fn fields(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let intent = idempotency_key(request.headers())?;
    let (body, input): (_, FieldRevision) = read_body(&app, request).await?;
    if !valid_fields(&input.fields) {
        return Err(Failure::bad("invalid_signing_fields"));
    }
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT pdf FROM signing_revisions WHERE project = $1 AND id = $2
             AND (owner_member_id IS NULL OR owner_member_id = $3)",
            &[&actor.workspace.project, &id, &actor.owner()],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    let pdf = STANDARD.encode(row.get::<_, &[u8]>(0));
    let job = json!({"pdf": pdf, "fields": input.fields}).to_string().into();
    prepare_upload(&app, &actor, &format!("fields:{id}:{intent}"), &digest(&body), job).await
}

#[derive(Deserialize)]
pub struct PagePreview {
    #[serde(default)]
    thumbnail: bool,
}

pub async fn page(
    State(app): State<Arc<App>>,
    Path((id, page)): Path<(String, usize)>,
    Query(preview): Query<PagePreview>,
    headers: HeaderMap,
) -> Result<Response> {
    let actor = editing_actor(&app, &headers).await?;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT pdf, pages FROM signing_revisions WHERE project = $1 AND id = $2
             AND (owner_member_id IS NULL OR owner_member_id = $3)",
            &[&actor.workspace.project, &id, &actor.owner()],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    raster_revision_page(
        &app,
        &actor.workspace.project,
        row.get(0),
        row.get(1),
        page,
        if preview.thumbnail { 160.0 } else { 1400.0 },
    )
    .await
}

async fn raster_revision_page(
    app: &App,
    scope: &str,
    pdf: &[u8],
    pages: Value,
    page: usize,
    longest_side: f64,
) -> Result<Response> {
    use axum::response::IntoResponse;
    let size =
        page.checked_sub(1).and_then(|index| pages.get(index)).ok_or_else(Failure::missing)?;
    let dimension =
        size["width"].as_f64().unwrap_or(1200.0).max(size["height"].as_f64().unwrap_or(1200.0));
    let job = json!({"pdf": STANDARD.encode(pdf), "page": page,
        "scale": (longest_side / dimension).min(1.5)})
    .to_string();
    let bytes = worker_job(&app.renderer, Operation::PrepareSigning, scope, false, job.into())
        .await
        .map_err(|failure| {
            Failure::new(
                StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                failure.code,
            )
        })?;
    Ok(([("content-type", "image/png")], bytes).into_response())
}

pub(super) async fn thumbnail(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    use axum::response::IntoResponse;
    let workspace = super::tracking_project(&app, &headers).await?;
    let db = app.db.get().await?;
    let row = db
        .query_opt(
            "SELECT d.revision_id,t.png FROM signing_envelopes e
          JOIN signing_envelope_documents d ON d.envelope_id=e.id AND d.position=1
          LEFT JOIN signing_cloud_thumbnails t ON t.revision_id=d.revision_id
         WHERE e.id=$1 AND e.project=$2 AND e.artifacts_purged_at IS NULL",
            &[&id, &workspace.project],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if let Some(png) = row.get::<_, Option<Vec<u8>>>(1) {
        return Ok(([("content-type", "image/png")], png).into_response());
    }
    let revision: &str = row.get(0);
    let source = db
        .query_one(
            "SELECT pdf,pages->0 FROM signing_revisions WHERE id=$1 AND project=$2",
            &[&revision, &workspace.project],
        )
        .await?;
    drop(db);
    let dimensions: Value = source.get(1);
    let side = dimensions["width"]
        .as_f64()
        .unwrap_or(1200.)
        .max(dimensions["height"].as_f64().unwrap_or(1200.));
    let job = json!({"pdf":STANDARD.encode(source.get::<_,&[u8]>(0)),"page":1,"scale":(220./side).min(1.)});
    let png = worker_job(
        &app.renderer,
        Operation::PrepareSigning,
        &workspace.project,
        false,
        job.to_string().into(),
    )
    .await
    .map_err(|_| Failure::bad("thumbnail_unavailable"))?;
    if png.len() > 262144 {
        return Err(Failure::bad("thumbnail_unavailable"));
    }
    app.db.get().await?.execute(
        "INSERT INTO signing_cloud_thumbnails(revision_id,png) VALUES ($1,$2) ON CONFLICT DO NOTHING",
        &[&revision,&&png[..]],
    ).await?;
    Ok(([("content-type", "image/png")], png).into_response())
}

pub(super) async fn lock_intent(
    tx: &deadpool_postgres::Transaction<'_>,
    operation: &str,
    project: &str,
    intent: &str,
) -> Result<()> {
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        &[&format!("pressjet-cloud-{operation}:{project}:{intent}")],
    )
    .await?;
    Ok(())
}

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Document {
    pub revision_id: String,
    pub pdf_sha256: String,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Signer,
    Approver,
    Witness,
    Reader,
    Cc,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Signer => "signer",
            Self::Approver => "approver",
            Self::Witness => "witness",
            Self::Reader => "reader",
            Self::Cc => "cc",
        }
    }

    pub(super) fn decides(self) -> bool {
        matches!(self, Self::Signer | Self::Approver | Self::Witness)
    }

    pub(super) fn stamps(self) -> bool {
        matches!(self, Self::Signer | Self::Witness)
    }
}

pub(super) fn valid_routes(routes: impl Iterator<Item = (Kind, i32)> + Clone) -> bool {
    let stages: HashSet<_> =
        routes.clone().filter_map(|(kind, stage)| kind.decides().then_some(stage)).collect();
    let Some(last_signer) =
        routes.clone().filter_map(|(kind, stage)| (kind == Kind::Signer).then_some(stage)).max()
    else {
        return false;
    };
    (1..=stages.len() as i32).all(|stage| stages.contains(&stage))
        && routes.into_iter().all(|(kind, stage)| match kind {
            Kind::Cc => stage == 0,
            Kind::Witness => stage > last_signer,
            _ => stages.contains(&stage),
        })
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Recipient {
    pub role: String,
    pub email: String,
    pub kind: Kind,
    #[serde(default)]
    pub stage: i32,
    #[serde(default)]
    pub auth: RecipientAuth,
    #[serde(default, skip_serializing_if = "omit_false")]
    pub delegation_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_code_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_meaning: Option<String>,
}

pub(super) fn omit_false(value: &bool) -> bool {
    !*value
}

pub(super) fn valid_delegation(kind: Kind, auth: RecipientAuth, allowed: bool) -> bool {
    !allowed || (kind.decides() && auth == RecipientAuth::EmailOtp)
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RecipientAuth {
    #[default]
    Link,
    EmailOtp,
    ExternalCode,
    EidEasy,
}

impl RecipientAuth {
    fn name(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::EmailOtp => "email_otp",
            Self::ExternalCode => "external_code",
            Self::EidEasy => "eid_easy",
        }
    }
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Open {
    pub documents: Vec<Document>,
    pub recipients: Vec<Recipient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_after_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_every_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_days: Option<i32>,
    #[serde(default, skip_serializing_if = "omit_false")]
    pub regulated_records: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_provider: Option<String>,
}

pub(super) fn validate_schedule(
    minutes: Option<i32>,
    repeat: Option<i32>,
    days: Option<i32>,
) -> Result<()> {
    if minutes.is_some_and(|value| !(1..=10_080).contains(&value)) {
        return Err(Failure::invalid("invalid_reminder_delay", Value::Null));
    }
    if repeat.is_some_and(|value| minutes.is_none() || !(60..=10_080).contains(&value)) {
        return Err(Failure::invalid("invalid_reminder_interval", Value::Null));
    }
    if days.is_some_and(|value| !(1..=90).contains(&value)) {
        return Err(Failure::invalid("invalid_signing_deadline", Value::Null));
    }
    Ok(())
}

pub async fn open(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let intent = idempotency_key(request.headers())?;
    let (body, input): (_, Open) = read_body(&app, request).await?;
    let reply = open_envelope(
        &app,
        &actor.workspace,
        actor.owner(),
        &format!("{}:{intent}", actor.namespace("send")),
        &digest(&body),
        input,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(reply)))
}

pub(super) async fn open_envelope(
    app: &App,
    sender: &Project,
    owner: Option<&str>,
    intent: &str,
    body_sha: &str,
    input: Open,
) -> Result<Value> {
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let result = open_in_transaction(app, sender, owner, &tx, intent, body_sha, input).await?;
    tx.commit().await?;
    Ok(result)
}

pub(super) fn check_cloud_recipients(recipients: &[Recipient], mail_enabled: bool) -> Result<()> {
    use std::collections::HashMap;
    let mut by_email: HashMap<String, Vec<&Recipient>> = HashMap::new();
    let mut codes = HashSet::new();
    for recipient in recipients {
        let valid_code = match (recipient.auth, &recipient.access_code_sha256) {
            (RecipientAuth::ExternalCode, Some(hash)) => {
                super::personal::fingerprint(hash) && codes.insert(hash)
            }
            (RecipientAuth::ExternalCode, None) | (_, Some(_)) => false,
            (_, None) => true,
        };
        if !valid_code {
            return Err(Failure::bad("invalid_recipient_access_code"));
        }
        if recipient.auth == RecipientAuth::EidEasy
            && (!recipient.kind.decides() || recipient.expected_name.is_none())
        {
            return Err(Failure::bad("eid_identity_name_required"));
        }
        if recipient.expected_name.as_deref().is_some_and(|name| {
            name != name.trim()
                || name.chars().count() > 64
                || !pressjet_engine::envelope::cloud_fields::valid_cloud_name(name)
        }) {
            return Err(Failure::bad("invalid_recipient_name"));
        }
        by_email.entry(recipient.email.to_ascii_lowercase()).or_default().push(recipient);
    }
    if !(1..=MAX_RECIPIENTS).contains(&recipients.len()) {
        return Err(Failure::invalid("signer_count_invalid", json!({"max":MAX_RECIPIENTS})));
    }
    for email in by_email.keys() {
        check_recipients(std::slice::from_ref(email), 1).map_err(shared)?;
    }
    for people in by_email.values().filter(|people| people.len() > 1) {
        let mut stages = HashSet::new();
        let mut names = HashSet::new();
        let dedicated = people.iter().all(|person| person.auth == RecipientAuth::ExternalCode);
        if people.iter().any(|person| {
            person.kind != Kind::Signer
                || person.delegation_allowed
                || (!dedicated
                    && (!mail_enabled
                        || person.auth != RecipientAuth::EmailOtp
                        || person.certificate_sha256.is_some()
                        || !stages.insert(person.stage)))
                || !person
                    .expected_name
                    .as_ref()
                    .is_some_and(|name| names.insert(name.to_lowercase()))
        }) {
            return Err(Failure::bad("distinct_recipients_required"));
        }
    }
    Ok(())
}

pub(super) async fn open_in_transaction(
    app: &App,
    sender: &Project,
    owner: Option<&str>,
    tx: &deadpool_postgres::Transaction<'_>,
    intent: &str,
    body_sha: &str,
    input: Open,
) -> Result<Value> {
    check_cloud_recipients(&input.recipients, app.mail_mode.enabled())?;
    let mut roles = HashSet::new();
    if input
        .recipients
        .iter()
        .any(|person| !identifier(&person.role) || !roles.insert(person.role.as_str()))
    {
        return Err(Failure::bad("invalid_recipient_roles"));
    }
    if !valid_routes(input.recipients.iter().map(|recipient| (recipient.kind, recipient.stage))) {
        return Err(Failure::invalid("signing_stages_invalid", Value::Null));
    }
    if input
        .recipients
        .iter()
        .any(|person| !valid_delegation(person.kind, person.auth, person.delegation_allowed))
    {
        return Err(Failure::invalid("invalid_delegation_policy", Value::Null));
    }
    let mut revision_ids = HashSet::new();
    if !(1..=MAX_DOCUMENTS).contains(&input.documents.len())
        || input.documents.iter().any(|doc| !revision_ids.insert(doc.revision_id.as_str()))
    {
        return Err(Failure::invalid(
            "invalid_envelope_documents",
            json!({"maxDocuments": MAX_DOCUMENTS}),
        ));
    }
    let revision_ids: Vec<_> = input.documents.iter().map(|doc| doc.revision_id.as_str()).collect();
    lock_intent(tx, "send", &sender.project, intent).await?;
    if let Some(row) = tx
        .query_opt(
            "SELECT id, review_sha, cloud_body_sha FROM signing_envelopes WHERE project = $1
         AND cloud_intent = $2 AND review_sha IS NOT NULL",
            &[&sender.project, &intent],
        )
        .await?
    {
        if row.get::<_, &str>(2) != body_sha {
            return Err(Failure::conflict("idempotency_key_reused"));
        }
        return Ok(
            json!({"envelopeId": row.get::<_, &str>(0), "reviewSha256": row.get::<_, &str>(1)}),
        );
    }
    for recipient in &input.recipients {
        app.mail_mode.check(&recipient.email).map_err(Failure::bad)?;
    }
    validate_schedule(
        input.reminder_after_minutes,
        input.reminder_every_minutes,
        input.expires_in_days,
    )?;
    if !app.mail_mode.enabled()
        && (input.reminder_after_minutes.is_some()
            || input.recipients.iter().any(|recipient| recipient.auth == RecipientAuth::EmailOtp))
    {
        return Err(Failure::conflict("email_delivery_disabled"));
    }
    let rows = tx.query(
        "SELECT r.pdf_sha, r.fields, octet_length(r.pdf) FROM unnest($2::text[]) WITH ORDINALITY ids(id, position)
         JOIN signing_revisions r ON r.id = ids.id AND r.project = $1
           AND (r.owner_member_id IS NULL OR r.owner_member_id = $3) ORDER BY ids.position",
        &[&sender.project, &revision_ids, &owner],
    ).await?;
    if rows.len() != input.documents.len() {
        return Err(Failure::missing());
    }
    let mut all_fields = Vec::new();
    let mut total_bytes = 0usize;
    for (reference, row) in input.documents.iter().zip(rows) {
        if row.get::<_, &str>(0) != reference.pdf_sha256 {
            return Err(Failure::conflict("revision_hash_mismatch"));
        }
        let fields: Vec<CloudField> =
            serde_json::from_value(row.get(1)).map_err(|_| Failure::internal())?;
        all_fields.extend(fields);
        total_bytes += row.get::<_, i32>(2) as usize;
    }
    if total_bytes > MAX_PACKET_BYTES || all_fields.len() > MAX_SIGNING_MARKS {
        return Err(Failure::invalid(
            "envelope_document_limit",
            json!({
            "maxBytes": MAX_PACKET_BYTES, "maxFields": MAX_SIGNING_MARKS}),
        ));
    }
    let signer_roles: HashSet<_> =
        input.recipients.iter().filter(|p| p.kind.stamps()).map(|p| p.role.as_str()).collect();
    let full_signatures: HashSet<_> = all_fields
        .iter()
        .filter(|field| field.mark == FieldMark::Signature)
        .map(|field| field.role.as_str())
        .collect();
    if signer_roles.is_empty()
        || signer_roles != full_signatures
        || all_fields.iter().any(|field| !signer_roles.contains(field.role.as_str()))
    {
        return Err(Failure::invalid("signer_fields_mismatch", Value::Null));
    }
    let hosted_certificate =
        input.certificate_provider.as_deref() == Some(super::hosted_signature::PROVIDER);
    if hosted_certificate
        || input.recipients.iter().any(|person| person.certificate_sha256.is_some())
    {
        let certificates: HashSet<_> = input
            .recipients
            .iter()
            .filter_map(|person| person.certificate_sha256.as_deref())
            .collect();
        let stages: HashSet<_> = input.recipients.iter().map(|person| person.stage).collect();
        if input.documents.len() != 1
            || total_bytes > MAX_CLOUD_PDF_BYTES
            || (!hosted_certificate && certificates.len() != input.recipients.len())
            || stages.len() != input.recipients.len()
            || all_fields.len() != input.recipients.len()
            || input.recipients.iter().any(|p| p.kind != Kind::Signer || p.delegation_allowed)
            || certificates.iter().any(|value| !super::personal::fingerprint(value))
        {
            return Err(Failure::invalid("unsupported_certificate_envelope", Value::Null));
        }
    }
    super::assurance::validate(app, &sender.project, &input)?;
    let eid_identity = input.recipients.iter().any(|person| person.auth == RecipientAuth::EidEasy);
    if eid_identity
        && !app.eid_identity.as_ref().is_some_and(|config| config.allows(&sender.project))
    {
        return Err(Failure::conflict("eid_identity_unavailable"));
    }
    let custom_consent =
        super::agreement_policy::snapshot(tx, &sender.project, input.regulated_records).await?;
    let reauthenticate: bool = tx.query_opt(
        "SELECT require_verified_decisions FROM signing_cloud_security_policies WHERE project=$1",
        &[&sender.project],
    ).await?.is_some_and(|row| row.get(0));
    let confirmations =
        super::regulated::assignments(tx, &sender.project, &input, app.mail_mode.enabled()).await?;
    if reauthenticate
        && !input.regulated_records
        && input
            .recipients
            .iter()
            .any(|person| person.kind.decides() && person.auth == RecipientAuth::Link)
    {
        return Err(Failure::bad("verified_recipient_required"));
    }
    let id = new_id()?;
    let review = serde_json::to_vec(&input.documents).map_err(|_| Failure::internal())?;
    let sha = digest(&review);
    tx.execute(
        "INSERT INTO signing_envelopes (id, project, revision_id, notify_by_email, signer_ui, signer_origin,
                                        review_sha, cloud_intent, cloud_body_sha, smtp_delivery, reminder_after_minutes, sent_by_member_id, public_verification, artifact_retention_days, require_verified_decisions, regulated_records, certificate_policy, certificate_provider, reminder_every_minutes, expires_at, custom_consent)
         VALUES ($1,$2,$3,$4,CASE WHEN NOT ($14 OR $19) THEN $5::text END,CASE WHEN NOT ($14 OR $19) THEN $6::text END,$7,$8,$9,$10,$11,$12,
                 (NOT $14 AND COALESCE((SELECT public_verification FROM signing_cloud_workspace_settings WHERE project = $2),false)),
                 CASE WHEN NOT $14 THEN (SELECT artifact_retention_days FROM signing_cloud_workspace_settings WHERE project = $2) END,
                 $13,$14,$15,$16,$17,clock_timestamp()+make_interval(hours => 24*COALESCE($18::int,7)),$20)",
        &[&id, &sender.project, &revision_ids[0], &app.mail_mode.enabled(),
          &sender.signer_ui.as_ref().map(|ui| ui.url.as_str()),
          &sender.signer_ui.as_ref().map(|ui| ui.origin.as_str()), &sha, &intent, &body_sha, &app.mail_mode.smtp(),
          &input.reminder_after_minutes, &owner, &reauthenticate, &input.regulated_records,
          &input.certificate_policy, &input.certificate_provider, &input.reminder_every_minutes, &input.expires_in_days, &(eid_identity||hosted_certificate),&custom_consent],
    ).await?;
    for (position, revision) in revision_ids.into_iter().enumerate() {
        tx.execute(
            "INSERT INTO signing_envelope_documents (envelope_id, project, position, revision_id)
             VALUES ($1,$2,$3,$4)",
            &[&id, &sender.project, &(position as i32 + 1), &revision],
        )
        .await?;
    }
    for (position, recipient) in input.recipients.iter().enumerate() {
        let participant = new_id()?;
        let version = if recipient.auth == RecipientAuth::EidEasy {
            4
        } else if input.regulated_records || input.certificate_policy.is_some() {
            3
        } else if reauthenticate || recipient.auth == RecipientAuth::ExternalCode {
            2
        } else {
            1
        };
        let token_sha = digest(
            super::super::assigned_invitation(&app.link_secret, &participant, None, version)
                .as_bytes(),
        );
        let confirmation = recipient.member_id.as_ref().and_then(|id| confirmations.get(id));
        let verified_version = confirmation.map(|item| item.0);
        let expected_name =
            confirmation.map(|item| item.1.as_str()).or(recipient.expected_name.as_deref());
        let stage = (recipient.kind != Kind::Cc).then_some(recipient.stage);
        let code = recipient
            .access_code_sha256
            .as_deref()
            .map(|hash| cloud_access::external_code(&app.link_secret, &id, hash));
        tx.execute(
            "INSERT INTO signing_participants
             (id, envelope_id, position, email, token_sha, signing_role, routing_stage, participant_kind, recipient_auth, delegation_allowed, certificate_sha, expected_name, external_code_sha,
              regulated_member_id,regulated_access_version,regulated_meaning)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)",
            &[&participant, &id, &(position as i32), &recipient.email, &token_sha,
              &recipient.role, &stage, &recipient.kind.name(), &recipient.auth.name(), &recipient.delegation_allowed,
              &recipient.certificate_sha256, &expected_name, &code, &recipient.member_id,
              &verified_version, &recipient.signature_meaning],
        ).await?;
    }
    if let Some(owner) = owner {
        // An immutable PDF included in a sent envelope becomes available to the workspace.
        tx.execute(
            "UPDATE signing_revisions SET owner_member_id = NULL
             WHERE project = $1 AND owner_member_id = $2
               AND id IN (SELECT revision_id FROM signing_envelope_documents WHERE envelope_id = $3)",
            &[&sender.project, &owner, &id],
        ).await?;
    }
    database::enqueue_stage_invitations(tx, &id, 1).await?;
    let mut event = json!({"documents": input.documents.len()});
    if let Some(owner) = owner {
        event["sentByMemberId"] = json!(owner);
    }
    database::cloud_event(tx, &id, "sent", &event).await?;
    let organization = super::super::billing::organization(sender);
    if app.invoicing.has_rate(organization) {
        super::super::invoicing::lock_usage(tx, organization).await?;
    }
    if let Some(limit) = app.plans.record(tx, sender, &id, input.documents.len() as i32).await? {
        return Err(Failure::invalid("usage_limit_reached", limit));
    }
    app.invoicing.rate_send(tx, &id, organization).await?;
    Ok(json!({"envelopeId": id, "reviewSha256": sha}))
}

pub(super) async fn documents(
    db: &impl GenericClient,
    id: &str,
    include_fields: bool,
) -> Result<Vec<Value>> {
    Ok(db.query(
        "SELECT d.position, r.id, r.pdf_sha, r.pages, r.fields, a.pdf_sha
         FROM signing_envelope_documents d JOIN signing_revisions r ON r.project = d.project AND r.id = d.revision_id
         LEFT JOIN signing_document_artifacts a ON a.envelope_id = d.envelope_id AND a.position = d.position
         WHERE d.envelope_id = $1 ORDER BY d.position",
        &[&id],
    ).await?.into_iter().map(|row| {
        let mut doc = json!({"position": row.get::<_, i32>(0), "revisionId": row.get::<_, &str>(1),
            "pdfSha256": row.get::<_, &str>(2), "pages": row.get::<_, Value>(3),
            "finalPdfSha256": row.get::<_, Option<&str>>(5)});
        if include_fields {
            doc["fields"] = row.get(4);
        }
        doc
    }).collect())
}

pub(super) async fn signer_fields(
    tx: &deadpool_postgres::Transaction<'_>,
    id: &str,
    role: &str,
) -> Result<Vec<(usize, CloudField)>> {
    let rows = tx.query(
        "SELECT d.position, r.fields
         FROM signing_envelope_documents d JOIN signing_revisions r ON r.project = d.project AND r.id = d.revision_id
         WHERE d.envelope_id = $1 ORDER BY d.position",
        &[&id],
    ).await?;
    let mut fields = Vec::new();
    for row in rows {
        let position = usize::try_from(row.get::<_, i32>(0)).map_err(|_| Failure::internal())?;
        let placed: Vec<CloudField> =
            serde_json::from_value(row.get(1)).map_err(|_| Failure::internal())?;
        fields.extend(
            placed.into_iter().filter(|field| field.role == role).map(|field| (position, field)),
        );
    }
    Ok(fields)
}

#[derive(Deserialize)]
pub(super) struct List {
    status: Option<String>,
    before: Option<String>,
    q: Option<String>,
}

pub async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<List>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let sender = tracking_project(&app, &headers).await?;
    let search = filter.q.as_deref().map(str::trim).filter(|value| !value.is_empty());
    if search.is_some_and(|value| value.len() > 254 || value.chars().any(char::is_control)) {
        return Err(Failure::bad("invalid_envelope_search"));
    }
    let connection = app.db.get().await?;
    let rows = connection.query(
        "WITH scoped AS NOT MATERIALIZED (
           SELECT id, revision_id, project, created_at, review_sha,
                  CASE WHEN status = 'open' AND expires_at <= now() THEN 'expired' ELSE status END AS state
           FROM signing_envelopes WHERE project = $1 AND review_sha IS NOT NULL
         ), page AS (
           SELECT e.* FROM scoped e
           WHERE ($2::text IS NULL OR e.state = $2)
             AND ($3::text IS NULL OR (e.created_at,e.id) < (SELECT created_at,id FROM scoped WHERE id = $3))
             AND ($4::text IS NULL OR e.id = $4 OR EXISTS (
                 SELECT 1 FROM signing_participants p WHERE p.envelope_id = e.id
                   AND starts_with(lower(p.email), lower($4))
             ))
           ORDER BY e.created_at DESC, e.id DESC LIMIT 51
         )
         SELECT e.id, e.review_sha, e.state, r.template_id,
                to_char(e.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
                (SELECT count(*) FROM signing_envelope_documents WHERE envelope_id = e.id),
                (SELECT array_agg(email ORDER BY position) FROM signing_participants WHERE envelope_id = e.id)
         FROM page e JOIN signing_revisions r ON r.id = e.revision_id AND r.project = e.project
         ORDER BY e.created_at DESC, e.id DESC",
        &[&sender.project, &filter.status, &filter.before, &search],
    ).await?;
    let envelopes: Vec<_> = rows
        .iter()
        .take(50)
        .map(|row| {
            json!({
                "envelopeId": row.get::<_, &str>(0), "reviewSha256": row.get::<_, &str>(1),
                "status": row.get::<_, &str>(2), "templateId": row.get::<_, &str>(3),
                "createdAt": row.get::<_, &str>(4), "documentCount": row.get::<_, i64>(5),
                "recipients": row.get::<_, Vec<&str>>(6),
            })
        })
        .collect();
    let before = (rows.len() > 50).then(|| rows[49].get::<_, &str>(0));
    Ok(Json(json!({"envelopes": envelopes, "before": before})))
}

pub async fn sender_artifact(
    State(app): State<Arc<App>>,
    Path((id, position, kind)): Path<(String, i32, String)>,
    headers: HeaderMap,
) -> Result<Response> {
    let sender = tracking_project(&app, &headers).await?;
    let (columns, condition, filename) = artifact(&kind)?;
    let sql = format!(
        "SELECT {columns} FROM signing_envelope_documents d
         JOIN signing_envelopes e ON e.id = d.envelope_id AND e.project = d.project
         JOIN signing_revisions r ON r.id = d.revision_id AND r.project = d.project
         LEFT JOIN signing_document_artifacts a ON a.envelope_id = d.envelope_id AND a.position = d.position
         WHERE e.id = $1 AND e.project = $2 AND d.position = $3 AND {condition}"
    );
    let row = app
        .db
        .get()
        .await?
        .query_opt(&sql, &[&id, &sender.project, &position])
        .await?
        .ok_or_else(Failure::missing)?;
    attachment(row.get(0), &row.get::<_, String>(1), filename, "application/pdf")
}

#[derive(Deserialize)]
pub struct ParticipantDocument {
    page: Option<usize>,
}

pub async fn participant_artifact(
    State(app): State<Arc<App>>,
    Path((position, kind)): Path<(i32, String)>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    Query(document): Query<ParticipantDocument>,
    headers: HeaderMap,
) -> Result<Response> {
    let token = token_sha(&headers)?;
    if document.page.is_some() && kind != "original" {
        return Err(Failure::missing());
    }
    let (columns, condition, filename) = artifact(&kind)?;
    let permissions = if kind == "pdf" {
        "AND (p.decision->>'action' = 'accept' OR p.participant_kind IN ('reader', 'cc'))"
    } else {
        "AND p.participant_kind <> 'cc'"
    };
    let sql = format!(
        "SELECT {columns}, r.pages, e.project FROM signing_participants p
         JOIN signing_participant_turns turns ON turns.id = p.id
         JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_envelope_documents d ON d.envelope_id = e.id AND d.project = e.project
         JOIN signing_revisions r ON r.id = d.revision_id AND r.project = d.project
         LEFT JOIN signing_artifacts bundle ON bundle.envelope_id = e.id
         LEFT JOIN signing_document_artifacts a ON a.envelope_id = d.envelope_id AND a.position = d.position
         WHERE p.token_sha = $1 AND ($2::text IS NULL OR e.signer_origin = $2) AND d.position = $3
           AND (CASE WHEN e.status = 'available' THEN bundle.published_at + interval '7 days'
                     ELSE e.expires_at END) > clock_timestamp()
           AND turns.unblocked AND e.status IN ('open','finalizing','available') AND {condition} {permissions}"
    );
    let row = app
        .db
        .get()
        .await?
        .query_opt(&sql, &[&token, &origin, &position])
        .await?
        .ok_or_else(Failure::missing)?;
    if let Some(page) = document.page {
        return raster_revision_page(&app, row.get(3), row.get(0), row.get(2), page, 1400.0).await;
    }
    attachment(row.get(0), &row.get::<_, String>(1), filename, "application/pdf")
}

fn artifact(kind: &str) -> Result<(&'static str, &'static str, &'static str)> {
    match kind {
        "original" => Ok(("r.pdf, r.pdf_sha", "true", "inline; filename=document.pdf")),
        "pdf" => Ok((
            "a.pdf, a.pdf_sha",
            "e.status = 'available' AND a.pdf IS NOT NULL",
            "attachment; filename=signed-document.pdf",
        )),
        _ => Err(Failure::missing()),
    }
}

#[derive(Deserialize)]
pub(super) struct After {
    after: Option<i64>,
}

async fn events_access(app: &App, headers: &HeaderMap, id: &str) -> Result<()> {
    let sender = project(app, headers).await?;
    app.db.get().await?.query_opt(
        "SELECT 1 FROM signing_envelopes WHERE project = $1 AND id = $2 AND review_sha IS NOT NULL",
        &[&sender.project, &id],
    ).await?.ok_or_else(Failure::missing)?;
    Ok(())
}

async fn event_page(db: &super::super::Database, id: &str, after: i64) -> Result<Vec<Value>> {
    let rows = db.get().await?.query(
        "SELECT cursor, kind, to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), data
         FROM signing_cloud_events WHERE envelope_id = $1 AND cursor > $2 ORDER BY cursor LIMIT 100",
        &[&id, &after],
    ).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "cursor": row.get::<_, i64>(0), "type": row.get::<_, &str>(1),
                "occurredAt": row.get::<_, &str>(2), "data": row.get::<_, Value>(3),
            })
        })
        .collect())
}

pub async fn events(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(filter): Query<After>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    events_access(&app, &headers, &id).await?;
    let cursor = filter.after.unwrap_or(0).max(0);
    let events = event_page(&app.db, &id, cursor).await?;
    let after = events.last().and_then(|event| event["cursor"].as_i64()).unwrap_or(cursor);
    Ok(Json(json!({"events": events, "after": after})))
}

pub async fn event_stream(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(filter): Query<After>,
    headers: HeaderMap,
) -> Result<Response> {
    use axum::response::IntoResponse;
    use axum::response::sse::{Event, Sse};
    use std::collections::VecDeque;
    use std::time::Duration;

    events_access(&app, &headers, &id).await?;
    let resume = headers
        .get("last-event-id")
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|value| value.parse::<i64>().ok())
                .ok_or_else(|| Failure::bad("invalid_event_cursor"))
        })
        .transpose()?;
    let after = resume.or(filter.after).unwrap_or(0).max(0);
    let browser = (!headers.contains_key(header::AUTHORIZATION)).then_some(headers);
    let feed = futures_util::stream::unfold(
        (app, browser, id, after, VecDeque::new()),
        |(app, browser, id, mut cursor, mut page): (_, _, String, i64, VecDeque<Value>)| async move {
            loop {
                if let Some(item) = page.pop_front() {
                    cursor = item["cursor"].as_i64().expect("integer event cursor");
                    let event = Event::default().id(cursor.to_string()).data(item.to_string());
                    return Some((
                        Ok::<_, std::convert::Infallible>(event),
                        (app, browser, id, cursor, page),
                    ));
                }
                if let Some(headers) = &browser
                    && super::sessions::current_actor(&app, headers).await.is_err()
                {
                    return None;
                }
                match event_page(&app.db, &id, cursor).await {
                    Ok(items) if !items.is_empty() => page.extend(items),
                    Ok(_) => tokio::time::sleep(Duration::from_secs(2)).await,
                    Err(_) => return None,
                }
            }
        },
    );
    Ok(Sse::new(feed).keep_alive(axum::response::sse::KeepAlive::default()).into_response())
}

#[derive(Deserialize)]
pub(super) struct Report {
    from: Option<String>,
    to: Option<String>,
    template: Option<String>,
    format: Option<String>,
    scope: Option<String>,
    workspace: Option<String>,
}

pub async fn report(
    State(app): State<Arc<App>>,
    Query(filter): Query<Report>,
    headers: HeaderMap,
) -> Result<Response> {
    use axum::response::IntoResponse;
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};

    let actor = actor(&app, &headers).await?;
    let organization = match filter.scope.as_deref() {
        None | Some("workspace") => None,
        Some("organization") => {
            if !actor.organization_admin() {
                return Err(Failure::new(StatusCode::FORBIDDEN, "organization_admin_required"));
            }
            Some(super::super::billing::organization(&actor.workspace))
        }
        _ => return Err(Failure::bad("invalid_report_scope")),
    };
    if let Some(workspace) = filter.workspace.as_deref() {
        let allowed =
            if let Some(id) = organization {
                app.db.get().await?.query_opt(
                "SELECT 1 FROM signing_cloud_workspaces WHERE id = $1 AND organization_id = $2",
                &[&workspace, &id],
            ).await?.is_some()
            } else {
                workspace == actor.workspace.project
            };
        if !allowed {
            return Err(Failure::missing());
        }
    }
    let date = |value: Option<String>| -> Result<Option<String>> {
        value
            .map(|value| {
                OffsetDateTime::parse(&value, &Rfc3339)
                    .map(|_| value)
                    .map_err(|_| Failure::bad("invalid_report_date"))
            })
            .transpose()
    };
    let from = date(filter.from)?;
    let to = date(filter.to)?;
    if let (Some(from), Some(to)) = (&from, &to) {
        let start = OffsetDateTime::parse(from, &Rfc3339).map_err(|_| Failure::internal())?;
        let end = OffsetDateTime::parse(to, &Rfc3339).map_err(|_| Failure::internal())?;
        if start >= end {
            return Err(Failure::bad("invalid_report_date_range"));
        }
    }
    let format = filter.format.as_deref().unwrap_or("json");
    if !matches!(format, "json" | "csv") {
        return Err(Failure::bad("invalid_report_format"));
    }
    let row = app.db.get().await?.query_one(
        "SELECT count(*), count(*) FILTER (WHERE e.status = 'available'),
                count(*) FILTER (WHERE e.status = 'open' AND e.expires_at > now()),
                count(*) FILTER (WHERE e.status = 'declined'),
                count(*) FILTER (WHERE e.status = 'revoked'),
                count(*) FILTER (WHERE e.status = 'open' AND e.expires_at <= now()),
                count(*) FILTER (WHERE e.status = 'finalizing'),
                avg(extract(epoch FROM a.published_at - e.created_at))::double precision,
                COALESCE(sum(d.documents), 0)::bigint,
                COALESCE(sum(d.documents) FILTER (WHERE e.status = 'available'), 0)::bigint,
                COALESCE(sum(p.pending) FILTER (WHERE e.status = 'open' AND e.expires_at > now()), 0)::bigint
         FROM signing_envelopes e JOIN signing_revisions r ON r.id = e.revision_id AND r.project = e.project
         LEFT JOIN signing_artifacts a ON a.envelope_id = e.id
         JOIN signing_cloud_workspaces w ON w.id = e.project
         CROSS JOIN LATERAL (SELECT count(*) AS documents FROM signing_envelope_documents WHERE envelope_id = e.id) d
         CROSS JOIN LATERAL (SELECT count(*) AS pending FROM signing_participants
             WHERE envelope_id = e.id AND participant_kind IN ('signer','witness') AND decision IS NULL) p
         WHERE e.review_sha IS NOT NULL AND
           (($5::text IS NULL AND e.project = $1) OR w.organization_id = $5)
           AND ($6::text IS NULL OR e.project = $6)
           AND ($2::text IS NULL OR e.created_at >= $2::text::timestamptz)
           AND ($3::text IS NULL OR e.created_at < $3::text::timestamptz)
           AND ($4::text IS NULL OR r.template_id = $4)",
        &[&actor.workspace.project, &from, &to, &filter.template, &organization, &filter.workspace],
    ).await?;
    let names = [
        "sent",
        "completed",
        "open",
        "declined",
        "revoked",
        "expired",
        "finalizing",
        "meanCompletionSeconds",
        "documentsSent",
        "completionRate",
        "documentsCompleted",
        "pendingSignatures",
    ];
    let sent: i64 = row.get(0);
    let completed: i64 = row.get(1);
    let rate = (sent != 0).then(|| completed as f64 / sent as f64);
    let values: Vec<_> = (0..7)
        .map(|column| json!(row.get::<_, i64>(column)))
        .chain([
            json!(row.get::<_, Option<f64>>(7)),
            json!(row.get::<_, i64>(8)),
            json!(rate),
            json!(row.get::<_, i64>(9)),
            json!(row.get::<_, i64>(10)),
        ])
        .collect();
    if format == "csv" {
        let fields: Vec<_> = values
            .iter()
            .map(|value| if value.is_null() { String::new() } else { value.to_string() })
            .collect();
        return Ok((
            [
                ("content-type", "text/csv; charset=utf-8"),
                ("content-disposition", "attachment; filename=envelopes.csv"),
            ],
            format!("{}\r\n{}\r\n", names.join(","), fields.join(",")),
        )
            .into_response());
    }
    let metrics: serde_json::Map<_, _> = names.into_iter().map(str::to_owned).zip(values).collect();
    Ok(Json(json!({"from": from, "to": to, "template": filter.template,
            "workspace": filter.workspace, "scope": filter.scope.as_deref().unwrap_or("workspace"), "metrics": metrics}))
        .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reassign {
    expected_email: String,
    email: String,
    expected_name: Option<String>,
    access_code_sha256: Option<String>,
}

async fn lock_open(
    tx: &deadpool_postgres::Transaction<'_>,
    id: &str,
    scope: &str,
) -> Result<mail::Mode> {
    let row = tx.query_opt(
        "SELECT status = 'open' AND expires_at > clock_timestamp(), notify_by_email, smtp_delivery FROM signing_envelopes
         WHERE id = $1 AND project = $2 AND review_sha IS NOT NULL FOR UPDATE",
        &[&id, &scope],
    ).await?.ok_or_else(Failure::missing)?;
    if !row.get::<_, bool>(0) {
        return Err(Failure::conflict("envelope_closed"));
    }
    Ok(mail::Mode::stored(row.get(1), row.get(2)))
}

async fn requeue_invitation(
    tx: &deadpool_postgres::Transaction<'_>,
    participant: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO signing_notifications (participant_id, kind) VALUES ($1, 'invitation')
         ON CONFLICT (participant_id, kind) DO UPDATE
         SET status = 'queued', claim_until = clock_timestamp(), attempt = 0,
             generation = signing_notifications.generation + 1",
        &[&participant],
    )
    .await?;
    Ok(())
}

async fn change_recipient(
    tx: &deadpool_postgres::Transaction<'_>,
    secret: &[u8],
    participant: &str,
    email: &str,
) -> Result<()> {
    let nonce = new_id()?;
    let version: i32 = tx
        .query_one(
            "SELECT signing_cloud_invitation_version(e.regulated_records,e.certificate_policy,e.require_verified_decisions,p.recipient_auth)
         FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id WHERE p.id=$1",
            &[&participant],
        )
        .await?
        .get(0);
    let token = super::super::assigned_invitation(secret, participant, Some(&nonce), version);
    tx.execute(
        "UPDATE signing_participants SET email = $1, invitation_nonce = $2, token_sha = $3 WHERE id = $4",
        &[&email, &nonce, &digest(token.as_bytes()), &participant],
    ).await?;
    tx.execute("DELETE FROM signing_otp_challenges WHERE participant_id = $1", &[&participant])
        .await?;
    tx.execute("DELETE FROM signing_cloud_eid_attempts WHERE participant_id=$1", &[&participant])
        .await?;
    tx.execute(
        "DELETE FROM signing_cloud_hosted_signatures WHERE participant_id=$1",
        &[&participant],
    )
    .await?;
    tx.execute(
        "UPDATE signing_notifications SET generation = generation + 1, status = 'skipped'
                WHERE participant_id = $1 AND kind = 'otp'",
        &[&participant],
    )
    .await?;
    tx.execute(
        "UPDATE signing_notifications n SET generation = generation + 1, attempt = 0, status = 'queued',
            claim_until = clock_timestamp() + make_interval(mins => e.reminder_after_minutes)
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE n.participant_id = p.id AND n.participant_id = $1 AND n.kind = 'reminder'
           AND (n.status = 'queued' OR e.reminder_every_minutes IS NOT NULL)
           AND e.reminder_after_minutes IS NOT NULL",
        &[&participant],
    )
    .await?;
    Ok(())
}

pub async fn reassign(
    State(app): State<Arc<App>>,
    Path((id, role)): Path<(String, String)>,
    request: Request,
) -> Result<Json<Value>> {
    let sender = project(&app, request.headers()).await?;
    let (_, input): (_, Reassign) = read_body(&app, request).await?;
    check_recipients(std::slice::from_ref(&input.email), 1).map_err(shared)?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let email_mode = lock_open(&tx, &id, &sender.project).await?;
    email_mode.check(&input.email).map_err(Failure::bad)?;
    let row = tx
        .query_opt(
        "SELECT p.id, p.email, p.decision IS NULL, routes.unblocked AND p.participant_kind <> 'cc', p.certificate_sha IS NOT NULL OR p.regulated_member_id IS NOT NULL,
                p.recipient_auth,p.expected_name,p.routing_stage,
                p.participant_kind='signer' AND NOT p.delegation_allowed
                    AND (p.certificate_sha IS NULL OR p.recipient_auth='external_code')
         FROM signing_participants p JOIN signing_participant_turns routes ON p.id = routes.id
         WHERE p.envelope_id = $1 AND p.signing_role = $2",
            &[&id, &role],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if !row.get::<_, bool>(2) {
        return Err(Failure::conflict("decision_already_recorded"));
    }
    let current: &str = row.get(1);
    if current != input.email && row.get::<_, bool>(4) {
        return Err(Failure::conflict("certificate_recipient_pinned"));
    }
    let reply = json!({"role": role, "email": input.email});
    if current == input.email && input.expected_name.is_none() && input.access_code_sha256.is_none()
    {
        return Ok(Json(reply));
    }
    if current != input.expected_email {
        return Err(Failure::conflict("recipient_changed"));
    }
    let participant: &str = row.get(0);
    let method: &str = row.get(5);
    let name = input.expected_name.as_deref().or(row.get::<_, Option<&str>>(6));
    if name.is_some_and(|name| {
        name != name.trim()
            || name.chars().count() > 64
            || !pressjet_engine::envelope::cloud_fields::valid_cloud_name(name)
    }) {
        return Err(Failure::bad("invalid_recipient_name"));
    }
    if row.get::<_, bool>(4) && input.expected_name.is_some() {
        return Err(Failure::conflict("certificate_recipient_pinned"));
    }
    let code = match (&input.access_code_sha256, method) {
        (Some(hash), "external_code") if super::personal::fingerprint(hash) => {
            Some(cloud_access::external_code(&app.link_secret, &id, hash))
        }
        (None, "external_code") if current == input.email => None,
        (None, method) if method != "external_code" => None,
        _ => return Err(Failure::bad("invalid_recipient_access_code")),
    };
    let conflicting = tx.query_one(
        "SELECT EXISTS (SELECT 1 FROM signing_participants other
         WHERE other.envelope_id=$1 AND other.id<>$2 AND (
            ($6::text IS NOT NULL AND other.external_code_sha=$6)
            OR (lower(other.email)=lower($3) AND (
                $4::text IS NULL OR other.expected_name IS NULL OR lower(other.expected_name)=lower($4)
                OR other.participant_kind<>'signer' OR other.delegation_allowed
                OR ($5='external_code' AND other.recipient_auth<>'external_code')
                OR ($5='email_otp' AND (other.recipient_auth<>'email_otp'
                     OR other.routing_stage=$7 OR other.certificate_sha IS NOT NULL))
                OR $5 IN ('link','eid_easy') OR other.recipient_auth='eid_easy' OR NOT $8))))",
        &[&id, &participant, &input.email, &name, &method, &code,
          &row.get::<_, Option<i32>>(7), &row.get::<_, bool>(8)],
    ).await?.get::<_, bool>(0);
    if conflicting {
        return Err(Failure::bad("distinct_recipients_required"));
    }
    change_recipient(&tx, &app.link_secret, participant, &input.email).await?;
    tx.execute(
        "UPDATE signing_participants SET expected_name=$2,external_code_sha=COALESCE($3,external_code_sha)
         WHERE id=$1",
        &[&participant, &name, &code],
    ).await?;
    if email_mode.enabled() && row.get::<_, bool>(3) {
        requeue_invitation(&tx, participant).await?;
    }
    database::cloud_event(&tx, &id, "reassigned", &json!({
        "participantId": participant, "role": role, "previousEmail": current, "email": input.email,
    })).await?;
    tx.commit().await?;
    Ok(Json(reply))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delegate {
    email: String,
}

pub async fn delegate(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    request: Request,
) -> Result<Json<Value>> {
    let hash = token_sha(request.headers())?;
    let proof = cloud_access::access_proof(request.headers()).map(str::to_owned);
    let (_, input): (_, Delegate) = read_body(&app, request).await?;
    check_recipients(std::slice::from_ref(&input.email), 1).map_err(shared)?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let envelope = tx.query_opt(
        "SELECT e.id FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE p.token_sha = $1 AND e.review_sha IS NOT NULL AND ($2::text IS NULL OR e.signer_origin = $2)
         FOR UPDATE OF e",
        &[&hash, &origin],
    ).await?.ok_or_else(Failure::missing)?;
    let id: &str = envelope.get(0);
    let row = tx.query_opt(
        "SELECT p.id, p.email, p.signing_role, p.delegation_allowed, e.notify_by_email, e.smtp_delivery,
                CASE WHEN challenge.verified_at + interval '20 minutes' > clock_timestamp() THEN challenge.nonce END
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_participant_turns turn ON p.id = turn.id
         LEFT JOIN signing_otp_challenges challenge ON challenge.participant_id = p.id
         WHERE e.id = $1 AND p.token_sha = $2 AND e.status = 'open' AND e.expires_at > clock_timestamp()
           AND p.decision IS NULL AND turn.unblocked",
        &[&id, &hash],
    ).await?.ok_or_else(Failure::missing)?;
    let email_mode = mail::Mode::stored(row.get(4), row.get(5));
    if !row.get::<_, bool>(3) || !email_mode.enabled() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "delegation_not_allowed"));
    }
    let participant: &str = row.get(0);
    if !cloud_access::proof_matches(&app, participant, row.get(6), proof.as_deref()) {
        return Err(Failure::new(StatusCode::FORBIDDEN, "access_challenge_required"));
    }
    email_mode.check(&input.email).map_err(Failure::bad)?;
    let current: &str = row.get(1);
    if current.eq_ignore_ascii_case(&input.email) {
        return Err(Failure::bad("delegation_same_recipient"));
    }
    if tx.query_opt(
        "SELECT 1 FROM signing_participants assigned
         JOIN signing_participants other ON assigned.envelope_id = other.envelope_id AND other.id <> assigned.id
         WHERE assigned.id = $1 AND lower(other.email) = lower($2)",
        &[&participant, &input.email],
    ).await?.is_some() {
        return Err(Failure::bad("distinct_recipients_required"));
    }
    change_recipient(&tx, &app.link_secret, participant, &input.email).await?;
    requeue_invitation(&tx, participant).await?;
    let role: &str = row.get(2);
    database::cloud_event(&tx, id, "delegated", &json!({
        "participantId": participant, "role": role, "previousEmail": current, "email": input.email,
    })).await?;
    tx.commit().await?;
    Ok(Json(json!({"status": "delegated"})))
}

pub async fn remind(
    State(app): State<Arc<App>>,
    Path((id, role)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let sender = project(&app, &headers).await?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    if !lock_open(&tx, &id, &sender.project).await?.enabled() {
        return Err(Failure::conflict("email_delivery_disabled"));
    }
    let row = tx.query_opt(
        "SELECT p.id FROM signing_participants p JOIN signing_participant_turns turn ON turn.id = p.id
         WHERE p.envelope_id = $1 AND p.signing_role = $2 AND p.decision IS NULL AND turn.unblocked
           AND p.participant_kind <> 'cc'",
        &[&id, &role],
    ).await?.ok_or_else(Failure::missing)?;
    let participant: &str = row.get(0);
    let recent = tx.query_opt(
        "SELECT 1 FROM signing_cloud_events WHERE envelope_id = $1 AND kind = 'reminded'
         AND data->>'participantId' = $2 AND occurred_at > clock_timestamp() - interval '5 minutes' LIMIT 1",
        &[&id, &participant],
    ).await?;
    if recent.is_none() {
        requeue_invitation(&tx, participant).await?;
        tx.execute(
            "UPDATE signing_notifications n SET
                 status = CASE WHEN e.reminder_every_minutes IS NULL THEN 'skipped' ELSE 'queued' END,
                 claim_until = CASE WHEN e.reminder_every_minutes IS NULL THEN n.claim_until
                      ELSE clock_timestamp()+make_interval(mins => e.reminder_every_minutes) END,
                 generation = n.generation + 1, attempt = 0
             FROM signing_envelopes e WHERE e.id = $2 AND n.participant_id = $1
               AND n.kind = 'reminder' AND (n.status = 'queued' OR e.reminder_every_minutes IS NOT NULL)",
            &[&participant, &id],
        )
        .await?;
        database::cloud_event(
            &tx,
            &id,
            "reminded",
            &json!({"participantId": participant, "role": role}),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"status": "queued"})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Deadline {
    expires_at: String,
    expected_version: i64,
}

pub(super) async fn deadline(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, request.headers()).await?;
    let (_, input): (_, Deadline) = read_body(&app, request).await?;
    let expires_at = time::OffsetDateTime::parse(
        &input.expires_at,
        &time::format_description::well_known::Rfc3339,
    )
    .map_err(|_| Failure::bad("invalid_signing_deadline"))?
    .unix_timestamp();
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    lock_open(&tx, &id, &actor.workspace.project).await?;
    let row = tx.query_one(
        "SELECT deadline_version,to_char(expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM signing_envelopes WHERE id=$1", &[&id],
    ).await?;
    if row.get::<_, i64>(0) != input.expected_version {
        return Err(Failure::conflict("deadline_changed"));
    }
    let result = tx.query_opt(
        "UPDATE signing_envelopes SET expires_at=to_timestamp($2::bigint),deadline_version=deadline_version+1
         WHERE id=$1 AND to_timestamp($2::bigint)>clock_timestamp()
           AND to_timestamp($2::bigint)<=clock_timestamp()+interval '2160 hours'
         RETURNING deadline_version,to_char(expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
        &[&id,&expires_at],
    ).await?.ok_or_else(|| Failure::bad("invalid_signing_deadline"))?;
    let deadline =
        json!({"expiresAt":result.get::<_, &str>(1), "deadlineVersion":result.get::<_, i64>(0)});
    let mut event = deadline.clone();
    event["previousExpiresAt"] = json!(row.get::<_, &str>(1));
    event["actor"] = json!(super::mfa::principal(&actor));
    database::cloud_event(&tx, &id, "deadline_changed", &event).await?;
    tx.commit().await?;
    Ok(Json(deadline))
}
