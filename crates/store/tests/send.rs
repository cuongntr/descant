//! Sending: one mail per client identifier (AC-009's repeated send and reused identifier), mail
//! that waits for a stopped worker, and what the store keeps across a reopen.

use descant_domain::ids::{MailId, ParticipantId, ParticipantKind};
use descant_domain::mail::{Body, Label, MailKind, MailState};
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

/// A labelled mail from the Human to the worker.
fn labelled(
    t: &Fixture,
    client: &str,
    kind: Option<MailKind>,
    reply_to: Option<MailId>,
) -> NewMail {
    NewMail {
        label: Label { kind, reply_to },
        ..t.mail(t.worker, client, "x")
    }
}

/// The label stored on `mail`, as `view` reads it.
fn label_of(t: &Fixture, mail: MailId) -> Label {
    let page = t.store.mail_page(t.team, None).unwrap();
    page.mails.iter().find(|m| m.id == mail).unwrap().label
}

#[test]
fn ac_022_a_mails_kind_and_reply_are_kept_and_read_back() {
    let mut t = common::fixture();
    let Sent::Recorded(first) = t.store.send(&labelled(&t, "c-1", None, None)).unwrap() else {
        panic!("first send records");
    };
    let reply = labelled(&t, "c-2", Some(MailKind::Ask), Some(first));
    let Sent::Recorded(second) = t.store.send(&reply).unwrap() else {
        panic!("second send records");
    };
    assert_eq!(label_of(&t, first), Label::default());
    assert_eq!(
        label_of(&t, second),
        Label {
            kind: Some(MailKind::Ask),
            reply_to: Some(first)
        }
    );
    assert_eq!(t.store.send(&reply).unwrap(), Sent::Repeated(second));
}

#[test]
fn ac_022_a_repeated_send_with_another_kind_or_reply_is_refused() {
    let mut t = common::fixture();
    let Sent::Recorded(first) = t.store.send(&labelled(&t, "c-1", None, None)).unwrap() else {
        panic!("first send records");
    };
    let Sent::Recorded(id) = t
        .store
        .send(&labelled(&t, "c-2", Some(MailKind::Note), None))
        .unwrap()
    else {
        panic!("second send records");
    };
    for changed in [
        labelled(&t, "c-2", Some(MailKind::Ask), None),
        labelled(&t, "c-2", None, None),
        labelled(&t, "c-2", Some(MailKind::Note), Some(first)),
    ] {
        assert!(
            matches!(t.store.send(&changed), Err(StoreError::ClientIdReused(f)) if f == id),
            "{changed:?}"
        );
    }
}

#[test]
fn ac_022_a_reply_to_a_mail_the_sender_cannot_see_is_refused_alike() {
    let (mut t, other) = team();
    // Mail between the worker and `other`: neither sent nor received by the Human.
    let unseen = NewMail {
        sender: t.worker,
        ..t.mail(other, "w-1", "between workers")
    };
    let Sent::Recorded(unseen) = t.store.send(&unseen).unwrap() else {
        panic!("records");
    };
    // Mail of another team, sent by its own Human.
    let elsewhere = t.store.create_team("u", "lead-peer", "", "/").unwrap();
    let their_human = t
        .store
        .add_participant(elsewhere, "human", ParticipantKind::Human)
        .unwrap();
    let their_worker = t
        .store
        .add_participant(elsewhere, "lead", ParticipantKind::Worker)
        .unwrap();
    let theirs = NewMail {
        team: elsewhere,
        sender: their_human,
        recipient: their_worker,
        ..t.mail(t.worker, "u-1", "theirs")
    };
    let Sent::Recorded(theirs) = t.store.send(&theirs).unwrap() else {
        panic!("records");
    };
    let missing = MailId::new(theirs.get() + 100);
    for named in [unseen, theirs, missing, MailId::new(u64::MAX)] {
        let reply = labelled(
            &t,
            &format!("r-{}", named.get()),
            Some(MailKind::Note),
            Some(named),
        );
        assert!(
            matches!(t.store.send(&reply), Err(StoreError::UnknownMail(m)) if m == named),
            "{named:?}"
        );
    }
    assert_eq!(t.store.pending_for(t.worker).unwrap().len(), 0);
}
