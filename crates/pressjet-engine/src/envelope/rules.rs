//! The operations that open, show and stop an envelope. Everything is decided from the values
//! given: the caller supplies `now` and the keys, and stores what comes back.

use std::collections::HashSet;

use super::canonical::{check_envelope, check_revision, sha256_hex};
use super::chain::{self, GENESIS, advance};
use super::model::{PageSize, Participant, Receipt, Revision, Status};
use super::{
    Envelope, EnvelopeError, EventKind, Instant, KeyRing, MAX_SIGNING_PARTICIPANTS, SCHEMA_VERSION,
    Seal, SigningField, Transition, effects,
};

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

/// Opens an envelope for `recipients`, one per role in field order. The first signer is invited.
pub fn open(
    revision: &Revision,
    recipients: &[String],
    expires_at: Option<Instant>,
    now: Instant,
    keys: &KeyRing,
) -> Result<Transition, EnvelopeError> {
    check_revision(revision, keys)?;
    if !(1..=MAX_SIGNING_PARTICIPANTS).contains(&recipients.len()) {
        return Err(EnvelopeError::SignerCountInvalid);
    }
    let mut seen = HashSet::new();
    if !recipients.iter().all(|email| email_valid(email) && seen.insert(email.to_ascii_lowercase()))
    {
        return Err(EnvelopeError::DistinctRecipientsRequired);
    }
    let roles: Vec<&str> = revision
        .fields
        .chunk_by(|a, b| a.role == b.role)
        .map(|group| group[0].role.as_str())
        .collect();
    if roles.len() != recipients.len() {
        return Err(EnvelopeError::RecipientCountMismatch { expected: roles.len() });
    }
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

/// Stops an envelope that is still open and not expired.
pub fn revoke(
    envelope: &Envelope,
    now: Instant,
    keys: &KeyRing,
) -> Result<Transition, EnvelopeError> {
    check_envelope(envelope, keys)?;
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
