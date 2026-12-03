//! Whole flows: open, decide and revoke, with the chain verified after every step.

use super::support::{self, keys, t};
use crate::envelope::rules::{DecisionImages, decide, revoke};
use crate::envelope::{Envelope, EnvelopeError, Event, Status, Transition, verify};

/// An envelope with the events written so far.
struct Flow {
    envelope: Envelope,
    events: Vec<Event>,
}

impl Flow {
    fn new(signers: usize) -> Flow {
        let revision = support::revision_for(signers);
        let emails: Vec<String> = (0..signers).map(|n| format!("s{n}@example.test")).collect();
        let opened = crate::envelope::rules::open(
            &revision,
            &emails,
            None,
            t("2026-12-02T10:00:00.123Z"),
            &keys(),
        )
        .unwrap();
        let flow = Flow { envelope: opened.envelope, events: opened.events };
        flow.check();
        flow
    }

    fn check(&self) {
        verify(&self.envelope, Some(&self.events), &keys()).unwrap();
    }

    fn apply(&mut self, transition: Transition) {
        self.envelope = transition.envelope;
        self.events.extend(transition.events);
        self.check();
    }

    fn accept(&mut self, position: usize) {
        let input = support::acceptance(&self.envelope, position);
        let transition =
            support::decide_for(&mut self.envelope, position, &input).unwrap().transition.unwrap();
        self.envelope = transition.envelope.clone();
        self.events.extend(transition.events);
        self.check();
    }

    fn decide_error(&self, position: usize, at: crate::envelope::Instant) -> EnvelopeError {
        let input = support::acceptance(&self.envelope, position);
        let token = support::token_of(&self.envelope, position);
        decide(
            &self.envelope,
            &token,
            &input,
            &support::client(),
            DecisionImages::default(),
            at,
            &keys(),
        )
        .unwrap_err()
    }
}

#[test]
fn two_signers_accept() {
    let mut flow = Flow::new(2);
    flow.accept(0);
    assert_eq!(flow.envelope.status, Status::Open);
    flow.accept(1);
    assert_eq!(flow.envelope.status, Status::Finalizing);
    assert_eq!(flow.events.len(), 3);
}

#[test]
fn the_second_signer_declines() {
    let mut flow = Flow::new(2);
    flow.accept(0);
    let input = support::declination(&flow.envelope, 1);
    let transition =
        support::decide_for(&mut flow.envelope, 1, &input).unwrap().transition.unwrap();
    flow.events.extend(transition.events);
    flow.check();
    assert_eq!(flow.envelope.status, Status::Declined);
    assert_eq!(flow.events.len(), 3);
}

#[test]
fn revoking_after_the_first_acceptance() {
    let mut flow = Flow::new(2);
    flow.accept(0);
    let at = t("2026-12-02T11:00:00.000Z");
    let transition = revoke(&flow.envelope, at, &keys()).unwrap();
    flow.apply(transition);
    assert_eq!(flow.envelope.status, Status::Revoked);
    assert_eq!(flow.events.len(), 3);
}

#[test]
fn expiry_between_signers() {
    let mut flow = Flow::new(2);
    flow.accept(0);
    let before = flow.envelope.clone();
    let error = flow.decide_error(1, flow.envelope.expires_at);
    assert_eq!(error, EnvelopeError::EnvelopeExpired);
    assert_eq!(flow.envelope, before);
    assert_eq!(flow.events.len(), 2);
    flow.check();
}

#[test]
fn a_repeated_decision_adds_no_event() {
    let mut flow = Flow::new(2);
    flow.accept(0);
    let input = support::acceptance(&flow.envelope, 0);
    let token = support::token_of(&flow.envelope, 0);
    let again = decide(
        &flow.envelope,
        &token,
        &input,
        &support::client(),
        DecisionImages::default(),
        t("2026-12-02T12:00:00.000Z"),
        &keys(),
    )
    .unwrap();
    assert!(again.transition.is_none());
    assert_eq!(flow.events.len(), 2);
    flow.check();
}

#[test]
fn out_of_turn_is_refused() {
    let flow = Flow::new(2);
    let error = flow.decide_error(1, t("2026-12-02T10:30:00.000Z"));
    assert_eq!(error, EnvelopeError::WaitingForPreviousSigner);
    assert_eq!(flow.events.len(), 1);
    flow.check();
}

#[test]
fn thirty_two_signers_accept() {
    let mut flow = Flow::new(32);
    for position in 0..32 {
        flow.accept(position);
        let expected = if position == 31 { Status::Finalizing } else { Status::Open };
        assert_eq!(flow.envelope.status, expected);
    }
    assert_eq!(flow.events.len(), 33);
    assert!(flow.envelope.participants.iter().all(|p| p.decision.is_some()));
}
