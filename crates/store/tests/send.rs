//! Sending: one mail per client identifier (AC-009's repeated send and reused identifier), mail
//! that waits for a stopped worker, and what the store keeps across a reopen.

use descant_domain::ids::{ParticipantId, ParticipantKind};
use descant_domain::mail::{Body, MailState};
use descant_store::{NewMail, RecordKind, Sent, Store, StoreError};

mod common;

use common::Fixture;

/// The common fixture with a second worker, `other`.
fn team() -> (Fixture, ParticipantId) {
    let mut t = common::fixture();
    let other = t
        .store
        .add_participant(t.team, "peer", ParticipantKind::Worker)
        .unwrap();
    (t, other)
}

#[test]
fn a_send_repeated_five_times_yields_one_mail() {
    let mut t = common::fixture();
    let m = t.mail(t.worker, "c-1", "please review");
    let Sent::Recorded(id) = t.store.send(&m).unwrap() else {
        panic!("first send records")
    };
    for _ in 0..4 {
        assert_eq!(t.store.send(&m).unwrap(), Sent::Repeated(id));
    }
    assert_eq!(t.store.pending_for(t.worker).unwrap().len(), 1);
    assert_eq!(t.store.body(id).unwrap().unwrap().as_str(), "please review");
}

#[test]
fn the_same_identifier_with_another_body_or_recipient_is_refused() {
    let (mut t, other) = team();
    let Sent::Recorded(id) = t.store.send(&t.mail(t.worker, "c-1", "a")).unwrap() else {
        panic!("first send records");
    };
    let other_body = t.store.send(&t.mail(t.worker, "c-1", "b"));
    assert!(matches!(other_body, Err(StoreError::ClientIdReused(first)) if first == id));
    let other_recipient = t.store.send(&t.mail(other, "c-1", "a"));
    assert!(matches!(other_recipient, Err(StoreError::ClientIdReused(first)) if first == id));
    assert_eq!(t.store.pending_for(other).unwrap().len(), 0);
}

#[test]
fn identifiers_are_per_sender() {
    let (mut t, other) = team();
    t.store.send(&t.mail(t.worker, "c-1", "a")).unwrap();
    let from_worker = NewMail {
        sender: t.worker,
        recipient: other,
        ..t.mail(other, "c-1", "x")
    };
    assert!(matches!(
        t.store.send(&from_worker).unwrap(),
        Sent::Recorded(_)
    ));
}

#[test]
fn mail_waits_for_a_worker_with_no_turn_across_a_reopen() {
    let mut t = common::fixture();
    let Sent::Recorded(id) = t.store.send(&t.mail(t.worker, "c-1", "a")).unwrap() else {
        panic!("records");
    };
    drop(t.store);
    let store = Store::open(&t.path).unwrap();
    let pending = store.pending_for(t.worker).unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|m| (m.id(), m.row().state))
            .collect::<Vec<_>>(),
        [(id, MailState::Recorded)]
    );
}

#[test]
fn mail_between_teams_is_refused() {
    let mut t = common::fixture();
    let elsewhere = t.store.create_team("u", "advisor", "", "/").unwrap();
    let stranger = t
        .store
        .add_participant(elsewhere, "advisor", ParticipantKind::Worker)
        .unwrap();
    let across = t.mail(stranger, "c-1", "a");
    assert!(matches!(t.store.send(&across), Err(StoreError::NotInTeam)));
}

#[test]
fn a_body_never_shows_in_debug_output() {
    let body = Body::new("the secret plan");
    assert_eq!(format!("{body:?}"), "Body(15 bytes)");
    let m = common::fixture().mail(ParticipantId::new(1), "c", "the secret plan");
    assert!(!format!("{m:?}").contains("secret"));
}

#[test]
fn the_record_keeps_entries_in_order() {
    let mut t = common::fixture();
    t.store
        .append_record(t.team, Some(t.worker), RecordKind::Start, "started lead")
        .unwrap();
    t.store
        .append_record(t.team, None, RecordKind::Refusal, "route_not_allowed")
        .unwrap();
    let kinds: Vec<_> = t
        .store
        .records(t.team)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(kinds, [RecordKind::Start, RecordKind::Refusal]);
}
