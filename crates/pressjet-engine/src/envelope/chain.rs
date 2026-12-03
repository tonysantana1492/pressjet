//! The hash-chained events of an envelope, the effects an integrator performs, the invitation
//! tokens and the verification of stored state. Everything is derived from the values given:
//! no clock, no randomness, no storage.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use super::canonical::{check_envelope, seal_envelope, sha256_hex};
use super::keys::Purpose;
use super::model::{Envelope, Participant, Status, whole};
use super::{EnvelopeError, Instant, KeyRing};

const EVENT_DOMAIN: &[u8] = b"pressjet-signing-event-v1\0";
const EFFECT_DOMAIN: &[u8] = b"pressjet-signing-effect-v1\0";
const INVITATION_DOMAIN: &[u8] = b"pressjet-signing-invitation-v2\0";
const ENVELOPE_ID_DOMAIN: &[u8] = b"pressjet-signing-envelope-id-v1\0";
const PARTICIPANT_ID_DOMAIN: &[u8] = b"pressjet-signing-participant-id-v1\0";
const RECEIPT_ID_DOMAIN: &[u8] = b"pressjet-signing-receipt-id-v1\0";

/// The `prevHash` of the first event.
pub(crate) const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// What happened in one transition.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum EventKind {
    Opened { revision_id: String, participant_ids: Vec<String> },
    Accepted { participant_id: String, receipt_id: String },
    Declined { participant_id: String, receipt_id: String },
    Revoked {},
    Sealed { pdf_sha256: String, evidence_sha256: String },
    Voided { reason: String },
}

impl EventKind {
    fn tag(&self) -> &'static str {
        match self {
            Self::Opened { .. } => "opened",
            Self::Accepted { .. } => "accepted",
            Self::Declined { .. } => "declined",
            Self::Revoked {} => "revoked",
            Self::Sealed { .. } => "sealed",
            Self::Voided { .. } => "voided",
        }
    }
}

/// The `data` member, written in declaration order.
#[derive(Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum Data<'a> {
    Opened { revision_id: &'a str, participant_ids: &'a [String] },
    Participant { participant_id: &'a str, receipt_id: &'a str },
    Revoked {},
    Sealed { pdf_sha256: &'a str, evidence_sha256: &'a str },
    Voided { reason: &'a str },
}

impl<'a> From<&'a EventKind> for Data<'a> {
    fn from(kind: &'a EventKind) -> Self {
        match kind {
            EventKind::Opened { revision_id, participant_ids } => {
                Data::Opened { revision_id, participant_ids }
            }
            EventKind::Accepted { participant_id, receipt_id }
            | EventKind::Declined { participant_id, receipt_id } => {
                Data::Participant { participant_id, receipt_id }
            }
            EventKind::Revoked {} => Data::Revoked {},
            EventKind::Sealed { pdf_sha256, evidence_sha256 } => {
                Data::Sealed { pdf_sha256, evidence_sha256 }
            }
            EventKind::Voided { reason } => Data::Voided { reason },
        }
    }
}

/// One link of the chain. Written as `{envelopeId, seq, type, at, prevHash, data, hash}`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub envelope_id: String,
    pub seq: u64,
    pub kind: EventKind,
    pub at: Instant,
    pub prev_hash: String,
    pub hash: String,
}

fn body<S: SerializeStruct>(out: &mut S, event: &Event) -> Result<(), S::Error> {
    out.serialize_field("envelopeId", &event.envelope_id)?;
    out.serialize_field("seq", &event.seq)?;
    out.serialize_field("type", event.kind.tag())?;
    out.serialize_field("at", &event.at)?;
    out.serialize_field("prevHash", &event.prev_hash)?;
    out.serialize_field("data", &Data::from(&event.kind))
}

/// An event without its hash: the bytes the hash covers.
struct Unhashed<'a>(&'a Event);

impl Serialize for Unhashed<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("Event", 6)?;
        body(&mut out, self.0)?;
        out.end()
    }
}

impl Serialize for Event {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("Event", 7)?;
        body(&mut out, self)?;
        out.serialize_field("hash", &self.hash)?;
        out.end()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawEvent {
    envelope_id: String,
    #[serde(deserialize_with = "whole")]
    seq: u64,
    #[serde(rename = "type")]
    tag: String,
    at: Instant,
    prev_hash: String,
    data: serde_json::Value,
    hash: String,
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Event, D::Error> {
        let raw = RawEvent::deserialize(deserializer)?;
        let mut tagged = serde_json::Map::new();
        tagged.insert("type".into(), raw.tag.into());
        tagged.insert("data".into(), raw.data);
        let kind = EventKind::deserialize(serde_json::Value::Object(tagged))
            .map_err(serde::de::Error::custom)?;
        Ok(Event {
            envelope_id: raw.envelope_id,
            seq: raw.seq,
            kind,
            at: raw.at,
            prev_hash: raw.prev_hash,
            hash: raw.hash,
        })
    }
}

impl Event {
    /// Reads a stored event. Any shape defect is `envelope_seal_invalid`. The hash is not
    /// checked here.
    pub fn parse(json: &[u8]) -> Result<Event, EnvelopeError> {
        serde_json::from_slice(json).map_err(|_| EnvelopeError::EnvelopeSealInvalid)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("an event always serialises")
    }
}

/// The written form without `hash`.
pub(crate) fn event_canonical(event: &Event) -> Vec<u8> {
    serde_json::to_vec(&Unhashed(event)).expect("an event always serialises")
}

fn event_hash(event: &Event) -> String {
    let mut bytes = EVENT_DOMAIN.to_vec();
    bytes.extend(event_canonical(event));
    sha256_hex(&bytes)
}

/// A side effect the integrator performs once, identified by `effect_id`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    pub effect_id: String,
    #[serde(flatten)]
    pub kind: EffectKind,
}

/// `Debug` prints an invitation token as `<redacted>`, so logging an effect never leaks it.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EffectKind {
    Invite { participant_id: String, role: String, email: String, token: String },
    Seal {},
    NotifyCompletion { participant_id: String, role: String, email: String },
}

impl fmt::Debug for EffectKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invite { participant_id, role, email, token: _ } => formatter
                .debug_struct("Invite")
                .field("participant_id", participant_id)
                .field("role", role)
                .field("email", email)
                .field("token", &"<redacted>")
                .finish(),
            Self::Seal {} => formatter.debug_struct("Seal").finish(),
            Self::NotifyCompletion { participant_id, role, email } => formatter
                .debug_struct("NotifyCompletion")
                .field("participant_id", participant_id)
                .field("role", role)
                .field("email", email)
                .finish(),
        }
    }
}

impl EffectKind {
    fn name(&self) -> &'static str {
        match self {
            Self::Invite { .. } => "invite",
            Self::Seal {} => "seal",
            Self::NotifyCompletion { .. } => "notifyCompletion",
        }
    }

    fn participant_id(&self) -> &str {
        match self {
            Self::Invite { participant_id, .. } | Self::NotifyCompletion { participant_id, .. } => {
                participant_id
            }
            Self::Seal {} => "",
        }
    }
}

/// The result of one operation: the new envelope, the events it appended and the effects the
/// integrator now owes.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub envelope: Envelope,
    pub events: Vec<Event>,
    pub effects: Vec<Effect>,
}

fn effect(envelope: &Envelope, kind: EffectKind) -> Effect {
    let mut bytes = EFFECT_DOMAIN.to_vec();
    for part in [envelope.envelope_id.as_str(), kind.name(), kind.participant_id()] {
        bytes.extend(part.as_bytes());
        bytes.push(0);
    }
    bytes.pop();
    Effect { effect_id: sha256_hex(&bytes), kind }
}

/// The effects the integrator owes for this state: an invitation to the next signer while
/// `open` and not expired, the seal while `finalizing`, the completion notices once
/// `available`. The seal is checked first.
pub fn effects(
    envelope: &Envelope,
    now: Instant,
    keys: &KeyRing,
) -> Result<Vec<Effect>, EnvelopeError> {
    check_envelope(envelope, keys)?;
    let mut ordered: Vec<&Participant> = envelope.participants.iter().collect();
    ordered.sort_by_key(|participant| participant.position);
    let found = match envelope.status {
        Status::Open if now < envelope.expires_at => {
            match ordered.into_iter().find(|participant| participant.decision.is_none()) {
                Some(next) => vec![effect(
                    envelope,
                    EffectKind::Invite {
                        participant_id: next.id.clone(),
                        role: next.role.clone(),
                        email: next.email.clone(),
                        token: token(envelope, next, keys)?,
                    },
                )],
                None => Vec::new(),
            }
        }
        Status::Finalizing => vec![effect(envelope, EffectKind::Seal {})],
        Status::Available => ordered
            .into_iter()
            .map(|participant| {
                effect(
                    envelope,
                    EffectKind::NotifyCompletion {
                        participant_id: participant.id.clone(),
                        role: participant.role.clone(),
                        email: participant.email.clone(),
                    },
                )
            })
            .collect(),
        _ => Vec::new(),
    };
    Ok(found)
}

/// Checks the seal and, given the stored events, the whole chain. The events are scanned in
/// order and the first defect names its sequence number; then a count different from
/// `version` names the first missing or extra one, and last the head hash.
pub fn verify(
    envelope: &Envelope,
    events: Option<&[Event]>,
    keys: &KeyRing,
) -> Result<(), EnvelopeError> {
    check_envelope(envelope, keys)?;
    let Some(events) = events else {
        return Ok(());
    };
    let mut previous = GENESIS;
    for (index, event) in events.iter().enumerate() {
        let seq = index as u64 + 1;
        let sound = event.seq == seq
            && event.envelope_id == envelope.envelope_id
            && event.prev_hash == previous
            && event.hash == event_hash(event);
        if !sound {
            return Err(EnvelopeError::EventChainBroken { seq });
        }
        previous = &event.hash;
    }
    let count = events.len() as u64;
    if count != envelope.version {
        return Err(EnvelopeError::EventChainBroken { seq: count.min(envelope.version) + 1 });
    }
    if previous != envelope.head_hash {
        return Err(EnvelopeError::EventChainBroken { seq: count.max(1) });
    }
    Ok(())
}

fn derive(domain: &[u8], parts: &[&[u8]]) -> String {
    let mut digest = Sha256::new();
    digest.update(domain);
    for part in parts {
        digest.update(part);
    }
    URL_SAFE_NO_PAD.encode(&digest.finalize()[..24])
}

pub(crate) fn envelope_id(revision_id: &str) -> String {
    derive(ENVELOPE_ID_DOMAIN, &[revision_id.as_bytes()])
}

pub(crate) fn participant_id(envelope_id: &str, position: u32) -> String {
    derive(PARTICIPANT_ID_DOMAIN, &[envelope_id.as_bytes(), b"\0", position.to_string().as_bytes()])
}

pub(crate) fn receipt_id(participant_id: &str) -> String {
    derive(RECEIPT_ID_DOMAIN, &[participant_id.as_bytes()])
}

/// The invitation token of a participant, derived with the key the envelope names. If that key
/// left the ring, the answer is `signing_keys_not_configured`.
pub(crate) fn token(
    envelope: &Envelope,
    participant: &Participant,
    keys: &KeyRing,
) -> Result<String, EnvelopeError> {
    let mac = keys
        .mac(
            &envelope.token_kid,
            Purpose::Invitation,
            &[INVITATION_DOMAIN, envelope.envelope_id.as_bytes(), participant.id.as_bytes()],
        )
        .ok_or(EnvelopeError::SigningKeysNotConfigured)?;
    Ok(format!("{}.{}", envelope.envelope_id, URL_SAFE_NO_PAD.encode(mac)))
}

/// The participant a token names: the prefix is the envelope id and the token's hash is the
/// stored `tokenSha256`. No key is needed.
pub(crate) fn participant_for_token<'e>(
    envelope: &'e Envelope,
    token: &str,
) -> Option<&'e Participant> {
    let (prefix, _) = token.split_once('.')?;
    if prefix != envelope.envelope_id {
        return None;
    }
    let digest = sha256_hex(token.as_bytes());
    envelope.participants.iter().find(|participant| participant.token_sha256 == digest)
}

/// Appends one event: the version grows, the event takes it as its `seq` and the current head
/// as `prevHash`, the head moves to the event's hash and the envelope is sealed again with the
/// current key. The caller changes status and other members first. On an error the envelope is
/// left as it was.
pub(crate) fn advance(
    envelope: &mut Envelope,
    kind: EventKind,
    at: Instant,
    keys: &KeyRing,
) -> Result<Event, EnvelopeError> {
    let mut next = envelope.clone();
    next.version += 1;
    let mut event = Event {
        envelope_id: next.envelope_id.clone(),
        seq: next.version,
        kind,
        at,
        prev_hash: next.head_hash.clone(),
        hash: String::new(),
    };
    event.hash = event_hash(&event);
    next.head_hash = event.hash.clone();
    seal_envelope(&mut next, keys)?;
    *envelope = next;
    Ok(event)
}
