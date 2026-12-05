//! The operations that open, show and stop an envelope. Everything is decided from the values
//! given: the caller supplies `now` and the keys, and stores what comes back.

use std::collections::HashSet;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::canonical::{check_envelope, check_revision, sha256_hex};
use super::chain::{self, GENESIS, advance};
use super::model::{Action, PageSize, Participant, Receipt, Revision, Status, Voided};
use super::{
    Envelope, EnvelopeError, EventKind, Instant, KeyRing, MAX_SIGNING_PARTICIPANTS, SCHEMA_VERSION,
    Seal, SigningField, SigningMark, Transition, effects, valid_signing_name,
};
use crate::stamp::image::check_png;

/// The consent text the signer agrees to.
pub const CONSENT: &str =
    "I have reviewed this version of the agreement and agree to sign it electronically.";
/// The version of [`CONSENT`] a decision must name.
pub const CONSENT_VERSION: &str = "pressjet-en-v1";
/// How long an envelope stays open when the caller names no expiry.
pub const DEFAULT_LIFETIME_DAYS: i64 = 7;
const MAX_LIFETIME_DAYS: i64 = 365;

/// What the signer's page needs to render one invitation.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// The envelope status, or `expired` for an open envelope past its expiry.
    pub status: String,
    pub revision_id: String,
    pub pdf_sha256: String,
    pub fields: Vec<SigningField>,
    pub pages: Vec<PageSize>,
    pub role: String,
    pub decision: Option<Receipt>,
    pub prior_acceptance: Option<PriorAcceptance>,
    pub consent_version: &'static str,
    pub consent: &'static str,
}

/// The earlier signer's acceptance, shown to the next signer.
#[derive(Clone, Debug, PartialEq)]
pub struct PriorAcceptance {
    pub receipt_id: String,
    pub name: Option<String>,
    pub role: String,
}

fn email_valid(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else { return false };
    email.len() <= 254
        && !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && email.bytes().all(|byte| byte.is_ascii_graphic())
}

/// The recipient rules of `open`: 1 to 32 valid, distinct (case-insensitive) emails, one per
/// signer.
pub fn check_recipients(recipients: &[String], signers: usize) -> Result<(), EnvelopeError> {
    if !(1..=MAX_SIGNING_PARTICIPANTS).contains(&recipients.len()) {
        return Err(EnvelopeError::SignerCountInvalid);
    }
    let mut seen = HashSet::new();
    if !recipients.iter().all(|email| email_valid(email) && seen.insert(email.to_ascii_lowercase()))
    {
        return Err(EnvelopeError::DistinctRecipientsRequired);
    }
    if signers != recipients.len() {
        return Err(EnvelopeError::RecipientCountMismatch { expected: signers });
    }
    Ok(())
}

fn roles_of(fields: &[SigningField]) -> Vec<&str> {
    fields.chunk_by(|a, b| a.role == b.role).map(|group| group[0].role.as_str()).collect()
}

/// Opens an envelope for `recipients`, one per role in field order. The first signer is invited.
pub fn open(
    revision: &Revision,
    recipients: &[String],
    expires_at: Option<Instant>,
    now: Instant,
    keys: &KeyRing,
) -> Result<Transition, EnvelopeError> {
    check_revision(revision, keys)?;
    let roles = roles_of(&revision.fields);
    check_recipients(recipients, roles.len())?;
    let default = now.plus_days(DEFAULT_LIFETIME_DAYS).ok_or(EnvelopeError::ExpiryInvalid)?;
    let expires_at = expires_at.unwrap_or(default);
    let latest = now.plus_days(MAX_LIFETIME_DAYS).ok_or(EnvelopeError::ExpiryInvalid)?;
    if expires_at <= now || expires_at > latest {
        return Err(EnvelopeError::ExpiryInvalid);
    }

    let envelope_id = chain::envelope_id(&revision.id);
    let mut envelope = Envelope {
        schema_version: SCHEMA_VERSION,
        envelope_id,
        version: 0,
        status: Status::Open,
        created_at: now,
        expires_at,
        token_kid: keys.current().to_owned(),
        revision: revision.clone(),
        participants: Vec::new(),
        final_: None,
        voided: None,
        head_hash: GENESIS.to_owned(),
        seal: Seal { kid: String::new(), mac: String::new() },
    };
    let mut participants = Vec::with_capacity(recipients.len());
    for (index, (email, role)) in recipients.iter().zip(roles).enumerate() {
        let position = index as u32;
        participants.push(Participant {
            id: chain::participant_id(&envelope.envelope_id, position),
            position,
            role: role.to_owned(),
            email: email.clone(),
            token_sha256: String::new(),
            request_sha256: None,
            decision: None,
        });
    }
    envelope.participants = participants;
    for index in 0..envelope.participants.len() {
        let issued = chain::token(&envelope, &envelope.participants[index], keys)?;
        envelope.participants[index].token_sha256 = sha256_hex(issued.as_bytes());
    }
    let kind = EventKind::Opened {
        revision_id: revision.id.clone(),
        participant_ids: envelope.participants.iter().map(|p| p.id.clone()).collect(),
    };
    let event = advance(&mut envelope, kind, now, keys)?;
    let effects = effects(&envelope, now, keys)?;
    Ok(Transition { envelope, events: vec![event], effects })
}

/// What the holder of `token` sees. Fails `invitation_invalid` for an unknown token and for a
/// signer whose predecessor has not accepted yet.
pub fn view(
    envelope: &Envelope,
    token: &str,
    now: Instant,
    keys: &KeyRing,
) -> Result<View, EnvelopeError> {
    check_envelope(envelope, keys)?;
    let participant =
        chain::participant_for_token(envelope, token).ok_or(EnvelopeError::InvitationInvalid)?;
    let prior = match participant.position.checked_sub(1) {
        None => None,
        Some(before) => {
            let earlier = envelope.participants.iter().find(|p| p.position == before);
            let accepted = earlier
                .and_then(|p| p.decision.as_ref())
                .filter(|receipt| receipt.action == super::Action::Accept)
                .ok_or(EnvelopeError::InvitationInvalid)?;
            Some(PriorAcceptance {
                receipt_id: accepted.receipt_id.clone(),
                name: accepted.name.clone(),
                role: accepted.role.clone(),
            })
        }
    };
    let status = if envelope.status == Status::Open && now >= envelope.expires_at {
        "expired".to_owned()
    } else {
        status_name(envelope.status).to_owned()
    };
    Ok(View {
        status,
        revision_id: envelope.revision.id.clone(),
        pdf_sha256: envelope.revision.pdf_sha256.clone(),
        fields: envelope.revision.fields.clone(),
        pages: envelope.revision.pages.clone(),
        role: participant.role.clone(),
        decision: participant.decision.clone(),
        prior_acceptance: prior,
        consent_version: CONSENT_VERSION,
        consent: CONSENT,
    })
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Open => "open",
        Status::Declined => "declined",
        Status::Revoked => "revoked",
        Status::Finalizing => "finalizing",
        Status::Available => "available",
        Status::Voided => "voided",
    }
}

/// The latest instant the envelope records: its creation, every decision, the seal and the
/// voiding.
fn latest_instant(envelope: &Envelope) -> Instant {
    let decisions = envelope.participants.iter().filter_map(|p| p.decision.as_ref());
    decisions
        .map(|receipt| receipt.accepted_at)
        .chain(envelope.final_.as_ref().map(|final_| final_.sealed_at))
        .chain(envelope.voided.as_ref().map(|voided| voided.at))
        .fold(envelope.created_at, Instant::max)
}

/// Refuses a `now` earlier than an instant the envelope already records, so the history never
/// runs backwards.
pub(crate) fn check_clock(envelope: &Envelope, now: Instant) -> Result<(), EnvelopeError> {
    if now < latest_instant(envelope) {
        return Err(EnvelopeError::ClockBehind);
    }
    Ok(())
}

/// Stops an envelope that is still open and not expired.
pub fn revoke(
    envelope: &Envelope,
    now: Instant,
    keys: &KeyRing,
) -> Result<Transition, EnvelopeError> {
    check_envelope(envelope, keys)?;
    check_clock(envelope, now)?;
    if envelope.status != Status::Open {
        return Err(EnvelopeError::EnvelopeClosed);
    }
    if now >= envelope.expires_at {
        return Err(EnvelopeError::EnvelopeExpired);
    }
    let mut next = envelope.clone();
    next.status = Status::Revoked;
    let event = advance(&mut next, EventKind::Revoked {}, now, keys)?;
    let effects = effects(&next, now, keys)?;
    Ok(Transition { envelope: next, events: vec![event], effects })
}

/// The longest reason an agreement can be voided with, in characters.
pub const MAX_VOID_REASON_CHARS: usize = 256;

/// Voids a completed agreement. The evidence is not rewritten; the voiding is recorded here.
pub fn void(
    envelope: &Envelope,
    reason: &str,
    now: Instant,
    keys: &KeyRing,
) -> Result<Transition, EnvelopeError> {
    check_envelope(envelope, keys)?;
    check_clock(envelope, now)?;
    if envelope.status != Status::Available {
        return Err(EnvelopeError::EnvelopeClosed);
    }
    if reason.is_empty()
        || reason != reason.trim()
        || reason.chars().count() > MAX_VOID_REASON_CHARS
        || !plain_text(reason)
    {
        return Err(EnvelopeError::VoidReasonInvalid);
    }
    let mut next = envelope.clone();
    next.status = Status::Voided;
    next.voided = Some(Voided { at: now, reason: reason.to_owned() });
    let event = advance(&mut next, EventKind::Voided { reason: reason.to_owned() }, now, keys)?;
    let effects = effects(&next, now, keys)?;
    Ok(Transition { envelope: next, events: vec![event], effects })
}

const DECISION_DOMAIN: &[u8] = b"pressjet-signing-decision-v1\0";
/// The longest user agent a receipt records, in bytes after trimming.
pub const MAX_USER_AGENT_BYTES: usize = 512;
const MAX_INITIALS_CHARS: usize = 12;

/// What the signer sent. Optional members that are absent are left out of the request hash.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionInput {
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initials: Option<String>,
    pub revision_id: String,
    pub pdf_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_acceptance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_version: Option<String>,
    pub consent: bool,
}

/// What the integrator's backend saw of the signer's connection. Never part of the request hash.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientFacts {
    pub ip_address: Option<IpAddr>,
    pub user_agent: Option<String>,
}

/// The drawn PNGs that came with the decision.
#[derive(Clone, Copy, Debug, Default)]
pub struct DecisionImages<'a> {
    pub signature: Option<&'a [u8]>,
    pub initials: Option<&'a [u8]>,
}

/// The receipt, and the transition that stores it: none when the decision was already recorded.
#[derive(Clone, Debug, PartialEq)]
pub struct Decided {
    pub receipt: Receipt,
    pub transition: Option<Transition>,
}

pub(crate) fn request_sha256(input: &DecisionInput, images: &DecisionImages<'_>) -> String {
    let mut bytes = DECISION_DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(input).expect("a decision always serialises"));
    for image in [images.signature, images.initials] {
        bytes.push(0);
        if let Some(image) = image {
            bytes.extend(sha256_hex(image).as_bytes());
        }
    }
    sha256_hex(&bytes)
}

/// The user agent a receipt records: trimmed, 1 to [`MAX_USER_AGENT_BYTES`] bytes, and only the
/// visible ASCII and tabs an HTTP header value carries (`HeaderValue::to_str`). Anything else is
/// left out. The pilot applies it to its `User-Agent` header.
pub fn reported_user_agent(agent: &str) -> Option<&str> {
    let agent = agent.trim();
    let visible = agent.bytes().all(|byte| matches!(byte, b'\t' | 0x20..=0x7e));
    (visible && !agent.is_empty() && agent.len() <= MAX_USER_AGENT_BYTES).then_some(agent)
}

/// Unicode format characters (general category Cf): invisible, and some reorder the text
/// around them, so a stored name or reason could read differently from what was sent.
fn is_format_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// Names and other short free text exclude control and invisible format characters.
pub(super) fn plain_text(text: &str) -> bool {
    !text.chars().any(|ch| ch.is_control() || is_format_char(ch))
}

/// The name that goes with a drawn signature: not painted, so only its shape is checked.
pub(super) fn drawn_name_valid(name: &str) -> bool {
    name == name.trim() && !name.is_empty() && name.chars().count() <= 64 && plain_text(name)
}

/// Checks what an acceptance carries against the signer's boxes. The boxes are checked in the
/// order of the signer's boxes in the revision, so when the name and the initials are both
/// refused, the signer's first refused box names the error, as the pilot always answered.
fn check_acceptance(
    fields: &[&SigningField],
    input: &DecisionInput,
    images: &DecisionImages<'_>,
    fits: fn(&SigningField, &str) -> bool,
) -> Result<(), EnvelopeError> {
    let name = input.name.as_deref();
    let initials = input.initials.as_deref();
    let name_fits = |field: &SigningField| match images.signature {
        Some(_) => name.is_some_and(drawn_name_valid),
        None => name.is_some_and(|name| fits(field, name)),
    };
    let initials_fit = |field: &SigningField| match images.initials {
        Some(_) => initials.is_none_or(|text| {
            valid_signing_name(text) && text.chars().count() <= MAX_INITIALS_CHARS
        }),
        None => initials.is_some_and(|text| fits(field, text)),
    };
    for field in fields {
        match field.mark {
            SigningMark::Signature if !name_fits(field) => {
                return Err(EnvelopeError::SignatureNameInvalid);
            }
            SigningMark::Initials if !initials_fit(field) => {
                return Err(EnvelopeError::SignatureInitialsInvalid);
            }
            _ => {}
        }
    }
    // The no-signature-box branch is unreachable for prepared revisions and is kept only for
    // equivalence. A signer without a signature box still gives a name; one without initials
    // boxes sends no initials, as text or as an image.
    let has = |mark: SigningMark| fields.iter().any(|field| field.mark == mark);
    if !has(SigningMark::Signature) {
        let named = match images.signature {
            Some(_) => name.is_some_and(drawn_name_valid),
            None => name.is_some(),
        };
        if !named {
            return Err(EnvelopeError::SignatureNameInvalid);
        }
    }
    if !has(SigningMark::Initials) && (initials.is_some() || images.initials.is_some()) {
        return Err(EnvelopeError::SignatureInitialsInvalid);
    }
    for image in [images.signature, images.initials].into_iter().flatten() {
        check_png(image).map_err(|_| EnvelopeError::SignatureImageInvalid)?;
    }
    if !input.consent || input.consent_version.as_deref() != Some(CONSENT_VERSION) {
        return Err(EnvelopeError::ConsentRequired);
    }
    Ok(())
}

/// What a decision is checked against, read from wherever the caller stores it.
#[derive(Clone, Copy, Debug)]
pub struct DecisionContext<'a> {
    /// Every field of the revision; the signer's own are those with `role == role`.
    pub fields: &'a [SigningField],
    /// The signer's role, which picks the signer's own fields out of `fields`.
    pub role: &'a str,
    /// The id of the revision the envelope was opened on; the decision must name it.
    pub revision_id: &'a str,
    /// The SHA-256 (lowercase hex) of that revision's PDF; the decision must name it.
    pub pdf_sha256: &'a str,
    /// The signer's position, counting from 0.
    pub position: usize,
    /// The receipt id of the previous signer's acceptance, if that signer accepted.
    pub prior_acceptance_id: Option<&'a str>,
}

/// The decision rules of `decide`, in this order: `revision_hash_mismatch`,
/// `waiting_for_previous_signer`, `prior_acceptance_changed`, then for an acceptance
/// `signature_name_invalid` or `signature_initials_invalid` (from the signer's first refused box,
/// in the order of the signer's boxes in the revision), `signature_image_invalid` and
/// `consent_required`, or for a decline `decline_has_signature_values`.
///
/// It does not look up the token, answer an identical repeat or check the status, the expiry
/// and the clock: those depend on the caller's storage. A signer with no fields of their own is
/// not checked here; that is the caller's internal error.
pub fn check_decision(
    context: &DecisionContext<'_>,
    input: &DecisionInput,
    images: &DecisionImages<'_>,
) -> Result<(), EnvelopeError> {
    check_decision_with(context, input, images, SigningField::fits_text)
}

pub(super) fn check_decision_with(
    context: &DecisionContext<'_>,
    input: &DecisionInput,
    images: &DecisionImages<'_>,
    fits: fn(&SigningField, &str) -> bool,
) -> Result<(), EnvelopeError> {
    if input.revision_id != context.revision_id || input.pdf_sha256 != context.pdf_sha256 {
        return Err(EnvelopeError::RevisionHashMismatch);
    }
    if context.position > 0 && context.prior_acceptance_id.is_none() {
        return Err(EnvelopeError::WaitingForPreviousSigner);
    }
    if input.prior_acceptance_id.as_deref() != context.prior_acceptance_id {
        return Err(EnvelopeError::PriorAcceptanceChanged);
    }
    if input.action == Action::Accept {
        let fields: Vec<&SigningField> =
            context.fields.iter().filter(|f| f.role == context.role).collect();
        check_acceptance(&fields, input, images, fits)
    } else if input.consent
        || input.consent_version.is_some()
        || input.name.is_some()
        || input.initials.is_some()
        || images.signature.is_some()
        || images.initials.is_some()
    {
        Err(EnvelopeError::DeclineHasSignatureValues)
    } else {
        Ok(())
    }
}

/// Records the decision of the holder of `token`: the pilot's rules, with an identical repeat
/// answering the stored receipt in any status. Client facts are the integrator's word.
pub fn decide(
    envelope: &Envelope,
    token: &str,
    decision: &DecisionInput,
    client: &ClientFacts,
    images: DecisionImages<'_>,
    now: Instant,
    keys: &KeyRing,
) -> Result<Decided, EnvelopeError> {
    check_envelope(envelope, keys)?;
    let participant =
        chain::participant_for_token(envelope, token).ok_or(EnvelopeError::InvitationInvalid)?;
    let request = request_sha256(decision, &images);
    if let Some(receipt) = &participant.decision
        && participant.request_sha256.as_deref() == Some(request.as_str())
    {
        return Ok(Decided { receipt: receipt.clone(), transition: None });
    }
    check_clock(envelope, now)?;
    if participant.decision.is_some() {
        return Err(EnvelopeError::DecisionAlreadyRecorded);
    }
    if envelope.status != Status::Open {
        return Err(EnvelopeError::EnvelopeClosed);
    }
    if now >= envelope.expires_at {
        return Err(EnvelopeError::EnvelopeExpired);
    }
    let prior = match participant.position.checked_sub(1) {
        None => None,
        Some(before) => envelope
            .participants
            .iter()
            .find(|p| p.position == before)
            .and_then(|p| p.decision.as_ref())
            .filter(|receipt| receipt.action == Action::Accept)
            .map(|receipt| receipt.receipt_id.as_str()),
    };
    let context = DecisionContext {
        fields: &envelope.revision.fields,
        role: &participant.role,
        revision_id: &envelope.revision.id,
        pdf_sha256: &envelope.revision.pdf_sha256,
        position: participant.position as usize,
        prior_acceptance_id: prior,
    };
    check_decision(&context, decision, &images)?;
    let accept = decision.action == Action::Accept;

    let reported_agent = client.user_agent.as_deref().and_then(reported_user_agent);
    let receipt = Receipt {
        receipt_id: chain::receipt_id(&participant.id),
        role: participant.role.clone(),
        action: decision.action,
        envelope_id: envelope.envelope_id.clone(),
        revision_id: decision.revision_id.clone(),
        pdf_sha256: decision.pdf_sha256.clone(),
        name: accept.then(|| decision.name.clone()).flatten(),
        email: participant.email.clone(),
        participant_id: participant.id.clone(),
        access_method: "invitation-link".to_owned(),
        consent_version: accept.then(|| CONSENT_VERSION.to_owned()),
        consent: accept.then(|| CONSENT.to_owned()),
        prior_acceptance_id: prior.map(str::to_owned),
        accepted_at: now,
        initials: accept.then(|| decision.initials.clone()).flatten(),
        ip_address: client.ip_address.filter(|_| accept),
        ip_address_source: client.ip_address.filter(|_| accept).map(|_| "integrator".to_owned()),
        user_agent: reported_agent.filter(|_| accept).map(str::to_owned),
        signature_image_sha256: images.signature.map(sha256_hex),
        initials_image_sha256: images.initials.map(sha256_hex),
    };

    let position = participant.position;
    let last = position as usize + 1 == envelope.participants.len();
    let mut next = envelope.clone();
    let stored = next
        .participants
        .iter_mut()
        .find(|p| p.position == position)
        .expect("the participant was just found");
    let participant_id = stored.id.clone();
    stored.decision = Some(receipt.clone());
    stored.request_sha256 = Some(request);
    let receipt_id = receipt.receipt_id.clone();
    let kind = if !accept {
        next.status = Status::Declined;
        EventKind::Declined { participant_id, receipt_id }
    } else {
        if last {
            next.status = Status::Finalizing;
        }
        EventKind::Accepted { participant_id, receipt_id }
    };
    let event = advance(&mut next, kind, now, keys)?;
    let effects = effects(&next, now, keys)?;
    Ok(Decided {
        receipt,
        transition: Some(Transition { envelope: next, events: vec![event], effects }),
    })
}
