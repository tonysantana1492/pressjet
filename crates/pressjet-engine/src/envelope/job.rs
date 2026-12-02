//! The ten signing operations as worker jobs: a thin adapter that parses the job body, calls the
//! operation of this module and writes the result as JSON. It holds no signing rule of its own.
//!
//! The job body is `{"operation", "now", "input"}`, plus `revisionId` (base64url of 24 bytes)
//! and, for a template, `template: {"id", "bytes"}` on `prepare`, where `bytes` is the template
//! file text exactly as the server read it. Every result is `{"ok": …}` or
//! `{"error": {"code", "status", "details"?}}`.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::{
    ClientFacts, DecisionImages, DecisionInput, Envelope, EnvelopeError, Event, FieldInput,
    Instant, KeyRing, Revision, TemplateInput, Transition, View,
};
use crate::images::decode_base64;
use crate::limits::Limits;
use crate::sign::Signer;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Job {
    operation: String,
    now: String,
    revision_id: Option<String>,
    template: Option<TemplateJob>,
    input: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateJob {
    id: String,
    bytes: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PrepareTemplateInput {
    template_id: String,
    template_sha256: Option<String>,
    data: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparePdfInput {
    pdf: Value,
    fields: Vec<FieldInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenInput {
    revision: Value,
    recipients: Vec<String>,
    expires_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewInput {
    envelope: Value,
    token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClientInput {
    ip_address: Option<String>,
    user_agent: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecideInput {
    envelope: Value,
    token: String,
    decision: DecisionInput,
    client: Option<ClientInput>,
    signature_image: Option<Value>,
    initials_image: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeOnly {
    envelope: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SealInput {
    envelope: Value,
    pdf: Value,
    images: Option<Vec<Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoidInput {
    envelope: Value,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoidCopyInput {
    envelope: Value,
    pdf: Value,
    label: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyInput {
    envelope: Value,
    events: Option<Vec<Value>>,
}

enum JobError {
    Invalid(String),
    Envelope(EnvelopeError),
}

impl From<EnvelopeError> for JobError {
    fn from(error: EnvelopeError) -> Self {
        Self::Envelope(error)
    }
}

fn invalid(message: impl Into<String>) -> JobError {
    JobError::Invalid(message.into())
}

/// What a client may be told about a refused input. A serde message quotes the offending value
/// (`invalid type: string "ana@example.test"`), so only a defect in the member names, which names
/// the member and no value, is kept; everything else is one fixed sentence.
fn input_error(error: &serde_json::Error, operation: &str) -> String {
    let text = error.to_string();
    for prefix in ["unknown field `", "missing field `", "duplicate field `"] {
        if let Some(rest) = text.strip_prefix(prefix)
            && let Some(end) = rest.find('`')
        {
            let name: String = rest[..end].chars().take(64).collect();
            return format!("{prefix}{name}`");
        }
    }
    format!("The {operation} input has a member of the wrong type or value")
}

fn parsed<T: DeserializeOwned>(value: Value, operation: &str) -> Result<T, JobError> {
    serde_json::from_value(value).map_err(|error| invalid(input_error(&error, operation)))
}

fn base64_of(value: &Value) -> Result<Vec<u8>, JobError> {
    decode_base64(Some(value)).map_err(JobError::Invalid)
}

fn envelope_of(value: &Value) -> Result<Envelope, JobError> {
    let bytes = serde_json::to_vec(value).map_err(|error| invalid(error.to_string()))?;
    Ok(Envelope::parse(&bytes)?)
}

fn revision_of(value: &Value) -> Result<Revision, JobError> {
    let bytes = serde_json::to_vec(value).map_err(|error| invalid(error.to_string()))?;
    Ok(Revision::parse(&bytes)?)
}

fn event_of(value: &Value) -> Result<Event, JobError> {
    let bytes = serde_json::to_vec(value).map_err(|error| invalid(error.to_string()))?;
    Ok(Event::parse(&bytes)?)
}

fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("signing values always serialise")
}

fn transition_json(transition: &Transition) -> Value {
    json!({
        "envelope": to_value(&transition.envelope),
        "events": to_value(&transition.events),
        "effects": to_value(&transition.effects),
    })
}

fn view_json(view: &View) -> Value {
    // Every field is named, so a new `View` member is a compile error here until it is written.
    let View {
        status,
        revision_id,
        pdf_sha256,
        fields,
        pages,
        role,
        decision,
        prior_acceptance,
        consent_version,
        consent,
    } = view;
    json!({
        "status": status,
        "revisionId": revision_id,
        "pdfSha256": pdf_sha256,
        "fields": to_value(fields),
        "pages": to_value(pages),
        "role": role,
        "decision": to_value(decision),
        "priorAcceptance": prior_acceptance.as_ref().map(|prior| json!({
            "receiptId": prior.receipt_id,
            "name": prior.name,
            "role": prior.role,
        })),
        "consentVersion": consent_version,
        "consent": consent,
    })
}

fn revision_id_of(text: Option<&str>) -> Result<[u8; 24], JobError> {
    let text = text.ok_or_else(|| invalid("prepare needs a revisionId"))?;
    URL_SAFE_NO_PAD
        .decode(text)
        .ok()
        .and_then(|bytes| <[u8; 24]>::try_from(bytes).ok())
        .ok_or_else(|| invalid("The revisionId is not 24 bytes of base64url"))
}

fn instant_of(text: &str, what: &str) -> Result<Instant, JobError> {
    Instant::parse(text).ok_or_else(|| invalid(format!("The {what} is not an RFC 3339 instant")))
}

/// Runs one signing job and writes its JSON result. It never fails: every refusal is a result.
pub fn run_job(body: &[u8], limits: &Limits, signer: Option<&Signer>, keys: &KeyRing) -> Vec<u8> {
    let result = match run(body, limits, signer, keys) {
        Ok(value) => json!({"ok": value}),
        Err(JobError::Invalid(message)) => {
            json!({"error": {"code": "invalid_request", "status": 400, "details": message}})
        }
        Err(JobError::Envelope(error)) => {
            let mut report = Map::new();
            report.insert("code".into(), json!(error.code()));
            report.insert("status".into(), json!(error.http_status()));
            if let Some(details) = error.details() {
                report.insert("details".into(), details);
            }
            json!({"error": report})
        }
    };
    serde_json::to_vec(&result).expect("a result always serialises")
}

fn run(
    body: &[u8],
    limits: &Limits,
    signer: Option<&Signer>,
    keys: &KeyRing,
) -> Result<Value, JobError> {
    let job: Job = serde_json::from_slice(body)
        .map_err(|error| invalid(input_error(&error, "signing job")))?;
    let now = instant_of(&job.now, "now")?;
    let operation = job.operation.as_str();
    let prepares = operation == "prepare";
    if !prepares && (job.revision_id.is_some() || job.template.is_some()) {
        return Err(invalid("Only prepare takes a revisionId or a template"));
    }
    match operation {
        "prepare" => prepare(job, limits, keys),
        "open" => {
            let input: OpenInput = parsed(job.input, operation)?;
            let expires = input.expires_at.as_deref().map(|t| instant_of(t, "expiresAt"));
            let expires = expires.transpose()?;
            let revision = revision_of(&input.revision)?;
            let transition = super::open(&revision, &input.recipients, expires, now, keys)?;
            Ok(transition_json(&transition))
        }
        "view" => {
            let input: ViewInput = parsed(job.input, operation)?;
            let view = super::view(&envelope_of(&input.envelope)?, &input.token, now, keys)?;
            Ok(view_json(&view))
        }
        "decide" => decide(job.input, now, keys),
        "revoke" => {
            let input: EnvelopeOnly = parsed(job.input, operation)?;
            let transition = super::revoke(&envelope_of(&input.envelope)?, now, keys)?;
            Ok(transition_json(&transition))
        }
        "seal" => {
            let signer = signer.ok_or(EnvelopeError::SigningNotConfigured)?;
            let input: SealInput = parsed(job.input, operation)?;
            let envelope = envelope_of(&input.envelope)?;
            let pdf = base64_of(&input.pdf)?;
            let images =
                input.images.iter().flatten().map(base64_of).collect::<Result<Vec<_>, _>>()?;
            let refs: Vec<&[u8]> = images.iter().map(Vec::as_slice).collect();
            let sealed = super::seal(&envelope, &pdf, &refs, signer, now, keys, limits)?;
            Ok(json!({
                "transition": transition_json(&sealed.transition),
                "pdf": STANDARD.encode(&sealed.pdf),
                "evidence": STANDARD.encode(&sealed.evidence),
            }))
        }
        "void" => {
            let input: VoidInput = parsed(job.input, operation)?;
            let envelope = envelope_of(&input.envelope)?;
            let transition = super::void(&envelope, &input.reason, now, keys)?;
            Ok(transition_json(&transition))
        }
        "void-copy" => {
            let signer = signer.ok_or(EnvelopeError::SigningNotConfigured)?;
            let input: VoidCopyInput = parsed(job.input, operation)?;
            let envelope = envelope_of(&input.envelope)?;
            let pdf = base64_of(&input.pdf)?;
            let copy = super::void_copy(
                &envelope,
                &pdf,
                input.label.as_deref(),
                signer,
                now,
                keys,
                limits,
            )?;
            Ok(json!({"pdf": STANDARD.encode(&copy)}))
        }
        "effects" => {
            let input: EnvelopeOnly = parsed(job.input, operation)?;
            let effects = super::effects(&envelope_of(&input.envelope)?, now, keys)?;
            Ok(json!({"effects": to_value(&effects)}))
        }
        "verify" => {
            let input: VerifyInput = parsed(job.input, operation)?;
            let envelope = envelope_of(&input.envelope)?;
            let events = input
                .events
                .as_ref()
                .map(|events| events.iter().map(event_of).collect::<Result<Vec<_>, _>>())
                .transpose()?;
            super::verify(&envelope, events.as_deref(), keys)?;
            Ok(json!({"valid": true}))
        }
        _ => Err(invalid("Unknown signing operation")),
    }
}

fn prepare(job: Job, limits: &Limits, keys: &KeyRing) -> Result<Value, JobError> {
    let revision_id = revision_id_of(job.revision_id.as_deref())?;
    let Value::Object(fields) = &job.input else {
        return Err(invalid("The input must be an object"));
    };
    match (fields.contains_key("templateId"), fields.contains_key("pdf")) {
        (true, false) => {
            let input: PrepareTemplateInput = parsed(job.input, "prepare")?;
            let template = job.template.ok_or_else(|| invalid("prepare needs a template"))?;
            if template.id != input.template_id {
                return Err(invalid("The template does not match templateId"));
            }
            let prepared = super::prepare_template(
                &TemplateInput {
                    template_id: &template.id,
                    template: template.bytes.as_bytes(),
                    expected_sha256: input.template_sha256.as_deref(),
                    data: &input.data,
                    revision_id,
                },
                keys,
                limits,
            )?;
            Ok(json!({
                "revision": to_value(&prepared.revision),
                "pdf": STANDARD.encode(&prepared.pdf),
            }))
        }
        (false, true) => {
            if job.template.is_some() {
                return Err(invalid("A PDF preparation takes no template"));
            }
            let input: PreparePdfInput = parsed(job.input, "prepare")?;
            let pdf = base64_of(&input.pdf)?;
            let revision = super::prepare_pdf(&pdf, &input.fields, revision_id, keys, limits)?;
            Ok(json!({"revision": to_value(&revision)}))
        }
        _ => Err(invalid("prepare takes exactly one of templateId and pdf")),
    }
}

fn decide(input: Value, now: Instant, keys: &KeyRing) -> Result<Value, JobError> {
    let input: DecideInput = parsed(input, "decide")?;
    let envelope = envelope_of(&input.envelope)?;
    let client = match input.client {
        None => ClientFacts::default(),
        Some(client) => ClientFacts {
            ip_address: client
                .ip_address
                .map(|text| text.parse())
                .transpose()
                .map_err(|_| invalid("The ipAddress is not an IP address"))?,
            user_agent: client.user_agent,
        },
    };
    let signature = input.signature_image.as_ref().map(base64_of).transpose()?;
    let initials = input.initials_image.as_ref().map(base64_of).transpose()?;
    let images = DecisionImages { signature: signature.as_deref(), initials: initials.as_deref() };
    let decided =
        super::decide(&envelope, &input.token, &input.decision, &client, images, now, keys)?;
    Ok(json!({
        "receipt": to_value(&decided.receipt),
        "transition": decided.transition.as_ref().map(transition_json),
    }))
}
