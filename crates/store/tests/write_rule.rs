//! The write rule on SQLite in scenarios the differential test reaches only by chance.

use descant_domain::batch::{MailRow, Refused};
use descant_domain::ids::TurnId;
use descant_domain::ids::{ClientId, MailId, ParticipantId, ParticipantKind};
use descant_domain::mail::{Body, Mail, MailState};
use descant_domain::turn::{AbandonCause, OpenTurn};
use descant_store::{Delivery, DeliveryOutcome, NewMail, Sent, Store, StoreError};

fn store_with_two_mails() -> (tempfile::TempDir, Store, ParticipantId, [MailId; 2]) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("descant.db")).unwrap();
    let team = store.create_team("t", "lead-peer").unwrap();
    let human = store
        .add_participant(team, "human", ParticipantKind::Human)
        .unwrap();
    let worker = store
        .add_participant(team, "lead", ParticipantKind::Worker)
        .unwrap();
    let mut ids = [MailId::new(0); 2];
    for (n, id) in ids.iter_mut().enumerate() {
        let mail = NewMail {
            team,
            sender: human,
            recipient: worker,
            client_id: ClientId::new(format!("c-{n}")),
            body: Body::new("b"),
        };
        let Sent::Recorded(new) = store.send(&mail).unwrap() else {
            panic!("the first send records");
        };
        *id = new;
    }
    (dir, store, worker, ids)
}

#[test]
fn a_refusal_after_an_earlier_mail_change_leaves_no_trace() {
    let (_dir, mut store, worker, [first, second]) = store_with_two_mails();
    let good = store.mail(first).unwrap().unwrap();
    let real = store.mail(second).unwrap().unwrap().row();
    let forged = Mail::restore(
        second,
        MailRow {
            redelivered: true,
            ..real
        },
    );
    let turn = store.next_turn_id().unwrap();
    let (_, batch) = OpenTurn::open(turn, worker, None, &[good, forged]).unwrap();
    let refused = store.apply(&batch);
    assert!(matches!(refused, Err(StoreError::Refused(Refused::MailRow(id))) if id == second));
    assert_eq!(store.turn(turn).unwrap(), None);
    for id in [first, second] {
        assert_eq!(store.deliveries(id).unwrap(), []);
        assert_eq!(
            store.mail(id).unwrap().unwrap().row().state,
            MailState::Recorded
        );
    }
}

#[test]
fn a_mail_named_twice_in_one_batch_is_refused() {
    let (_dir, mut store, worker, [first, second]) = store_with_two_mails();
    let a = store.mail(first).unwrap().unwrap();
    let b = store.mail(second).unwrap().unwrap();
    let turn = store.next_turn_id().unwrap();
    let (_, batch) = OpenTurn::open(turn, worker, None, &[a.clone(), b, a]).unwrap();
    let refused = store.apply(&batch);
    assert!(matches!(refused, Err(StoreError::Refused(Refused::MailRow(id))) if id == first));
    assert_eq!(store.deliveries(first).unwrap(), []);
}

#[test]
fn a_new_mail_is_recorded_only_by_send() {
    let (_dir, mut store, worker, _) = store_with_two_mails();
    let (_, batch) = Mail::record(MailId::new(99), worker);
    assert!(matches!(
        store.apply(&batch),
        Err(StoreError::RecordThroughSend)
    ));
    assert_eq!(store.mail(MailId::new(99)).unwrap(), None);
}

#[test]
fn deliveries_are_in_the_order_of_the_offers_whatever_the_turn_ids() {
    let (_dir, mut store, worker, [first, _]) = store_with_two_mails();
    for turn in [TurnId::new(100), TurnId::new(1)] {
        let pending = store.pending_for(worker).unwrap();
        let (open, batch) = OpenTurn::open(turn, worker, None, &pending).unwrap();
        store.apply(&batch).unwrap();
        let offered = store.offered_in(turn).unwrap();
        let ended = open.abandon(AbandonCause::ProcessExited);
        store.apply(&ended.return_batch(&offered).unwrap()).unwrap();
    }
    let returned = Some(DeliveryOutcome::Returned);
    assert_eq!(
        store.deliveries(first).unwrap(),
        [
            Delivery {
                turn: TurnId::new(100),
                outcome: returned
            },
            Delivery {
                turn: TurnId::new(1),
                outcome: returned
            },
        ]
    );
}
