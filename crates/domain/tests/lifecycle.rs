//! The mail lifecycle through `domain`'s public API and the model store, one scenario per rule.

mod common;

use common::{Refused, Store};
use descant_domain::batch::{MailRow, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, TurnId};
use descant_domain::mail::{Mail, MailError, MailState};
use descant_domain::turn::{
    AbandonCause, OpenTurn, Outcome, ReportedEnd, Settlement, TurnError, UnfinishedReason,
};

const WORKER: ParticipantId = ParticipantId::new(1);
const HUMAN: ParticipantId = ParticipantId::new(2);
const T10: TurnId = TurnId::new(10);

fn end(outcome: Outcome, agent_turn: Option<&str>) -> ReportedEnd {
    ReportedEnd {
        agent_turn: agent_turn.map(AgentTurnId::new),
        outcome,
    }
}

/// A store with mail 1 and 2 to the worker offered in turn 10.
fn with_offered_turn() -> (Store, OpenTurn) {
    let mut store = Store::default();
    for id in [1, 2] {
        store
            .apply(&Mail::record(MailId::new(id), WORKER).1)
            .unwrap();
    }
    let pending = store.pending_for(WORKER);
    let (turn, batch) = OpenTurn::open(T10, WORKER, None, &pending).unwrap();
    store.apply(&batch).unwrap();
    (store, turn)
}

fn row(store: &Store, id: u64) -> MailRow {
    store.mails[&MailId::new(id)]
}

#[test]
fn opening_a_turn_offers_the_workers_pending_mail_in_one_batch() {
    let (store, turn) = with_offered_turn();
    assert_eq!(turn.id(), T10);
    assert_eq!(row(&store, 1).state, MailState::Offered(T10));
    assert_eq!(row(&store, 2).state, MailState::Offered(T10));
    assert_eq!(store.turns[&T10], (WORKER, TurnRow::Open(None)));
}

#[test]
fn a_completed_turn_acknowledges_its_batch_together_with_the_turn() {
    let (mut store, turn) = with_offered_turn();
    let Settlement::Completed(proof) = turn.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    let batch = proof.acknowledge(&store.offered_in(T10)).unwrap();
    store.apply(&batch).unwrap();
    assert_eq!(row(&store, 1).state, MailState::Acknowledged(T10));
    assert_eq!(row(&store, 2).state, MailState::Acknowledged(T10));
    assert_eq!(store.turns[&T10].1, TurnRow::Completed);
}

#[test]
fn an_unfinished_turn_returns_its_batch_marked_redelivered() {
    for outcome in [Outcome::Interrupted, Outcome::Failed] {
        let (mut store, turn) = with_offered_turn();
        let Settlement::Unfinished(ended) = turn.settle(&end(outcome, None)) else {
            panic!("expected unfinished for {outcome:?}");
        };
        store
            .apply(&ended.return_batch(&store.offered_in(T10)).unwrap())
            .unwrap();
        assert_eq!(row(&store, 1).state, MailState::Recorded);
        assert!(row(&store, 1).redelivered);
        assert_eq!(
            store.turns[&T10].1,
            TurnRow::Unfinished(UnfinishedReason::Reported(outcome))
        );
    }
}

#[test]
fn every_abandon_cause_ends_the_turn_unfinished() {
    for cause in [
        AbandonCause::ProcessExited,
        AbandonCause::DaemonRestarted,
        AbandonCause::WriteFailed,
        AbandonCause::StartFailed,
    ] {
        let (mut store, turn) = with_offered_turn();
        let ended = turn.abandon(cause);
        assert_eq!(ended.reason(), UnfinishedReason::Abandoned(cause));
        store
            .apply(&ended.return_batch(&store.offered_in(T10)).unwrap())
            .unwrap();
        assert!(row(&store, 2).redelivered);
    }
}

#[test]
fn a_bound_turn_takes_only_an_end_with_its_own_agent_id() {
    let (mut store, mut turn) = with_offered_turn();
    store
        .apply(&turn.bind(AgentTurnId::new("codex-a")).unwrap())
        .unwrap();
    assert_eq!(
        turn.bind(AgentTurnId::new("codex-b")),
        Err(TurnError::AlreadyBound)
    );

    let Settlement::Stray(turn) = turn.settle(&end(Outcome::Completed, Some("codex-b"))) else {
        panic!("another agent id must be stray");
    };
    let Settlement::Stray(turn) = turn.settle(&end(Outcome::Completed, None)) else {
        panic!("a missing agent id must be stray once bound");
    };
    let Settlement::Completed(proof) = turn.settle(&end(Outcome::Completed, Some("codex-a")))
    else {
        panic!("its own id completes it");
    };
    store
        .apply(&proof.acknowledge(&store.offered_in(T10)).unwrap())
        .unwrap();
}

#[test]
fn an_unbound_turn_refuses_an_end_that_names_some_agent_turn() {
    let (_, turn) = with_offered_turn();
    assert!(matches!(
        turn.settle(&end(Outcome::Completed, Some("x"))),
        Settlement::Stray(_)
    ));
}

#[test]
fn a_worker_has_at_most_one_open_turn() {
    let (mut store, first) = with_offered_turn();
    let second = OpenTurn::open(TurnId::new(11), WORKER, Some(&first), &[]);
    assert_eq!(second.unwrap_err(), TurnError::AlreadyOpen(T10));
    // A caller that does not pass the open turn is stopped by the store.
    let (_, batch) = OpenTurn::open(TurnId::new(11), WORKER, None, &[]).unwrap();
    assert_eq!(store.apply(&batch), Err(Refused::SecondOpenTurn(WORKER)));
}

#[test]
fn a_mail_not_offered_in_the_turn_is_not_acknowledged_and_nothing_is() {
    let (mut store, turn) = with_offered_turn();
    store
        .apply(&Mail::record(MailId::new(3), WORKER).1)
        .unwrap();
    let Settlement::Completed(proof) = turn.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    let mut mails = store.offered_in(T10);
    mails.push(store.mail(MailId::new(3)));
    let refused = proof.acknowledge(&mails).unwrap_err();
    assert_eq!(
        refused,
        MailError::NotOfferedInThisTurn(MailId::new(3), MailState::Recorded)
    );
}

#[test]
fn ending_a_turn_while_mail_is_still_offered_in_it_is_refused() {
    let (mut store, turn) = with_offered_turn();
    let Settlement::Completed(proof) = turn.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    let only_one = vec![store.mail(MailId::new(1))];
    let before = store.clone();
    let refused = store.apply(&proof.acknowledge(&only_one).unwrap());
    assert_eq!(refused, Err(Refused::MailLeftOffered(MailId::new(2))));
    assert_eq!(store, before);
}

#[test]
fn the_human_has_no_turns() {
    let mut store = Store::default();
    store.apply(&Mail::record(MailId::new(1), HUMAN).1).unwrap();
    let pending = store.pending_for(HUMAN);
    let (_, batch) = OpenTurn::open(T10, HUMAN, None, &pending).unwrap();
    assert_eq!(store.apply(&batch), Err(Refused::NotAWorker(HUMAN)));
    assert_eq!(store.mails[&MailId::new(1)].state, MailState::Recorded);
}

#[test]
fn a_turn_opens_with_all_of_its_workers_pending_mail() {
    let mut store = Store::default();
    for id in [1, 2] {
        store
            .apply(&Mail::record(MailId::new(id), WORKER).1)
            .unwrap();
    }
    let only_one = vec![store.mail(MailId::new(1))];
    let (_, batch) = OpenTurn::open(T10, WORKER, None, &only_one).unwrap();
    assert_eq!(
        store.apply(&batch),
        Err(Refused::PendingLeftBehind(MailId::new(2)))
    );
    let (_, empty) = OpenTurn::open(T10, WORKER, None, &[]).unwrap();
    assert_eq!(
        store.apply(&empty),
        Err(Refused::PendingLeftBehind(MailId::new(1)))
    );

    // Mail recorded after the turn opened waits for the next turn.
    let (_, batch) = OpenTurn::open(T10, WORKER, None, &store.pending_for(WORKER)).unwrap();
    store.apply(&batch).unwrap();
    store
        .apply(&Mail::record(MailId::new(3), WORKER).1)
        .unwrap();
    assert_eq!(store.mails[&MailId::new(3)].state, MailState::Recorded);
}

#[test]
fn only_recorded_mail_for_the_turns_worker_is_offered() {
    let mut store = Store::default();
    store.apply(&Mail::record(MailId::new(1), HUMAN).1).unwrap();
    let theirs = store.mail(MailId::new(1));
    let refused = OpenTurn::open(T10, WORKER, None, &[theirs]).unwrap_err();
    assert_eq!(
        refused,
        TurnError::Mail(MailError::NotTheRecipient(MailId::new(1)))
    );

    let (store, _) = with_offered_turn();
    let offered = store.mail(MailId::new(1));
    let refused = OpenTurn::open(TurnId::new(11), WORKER, None, &[offered]).unwrap_err();
    assert_eq!(
        refused,
        TurnError::Mail(MailError::NotRecorded(
            MailId::new(1),
            MailState::Offered(T10)
        ))
    );
}

#[test]
fn a_wrongly_restored_value_changes_nothing() {
    // A turn restored as open after it ended.
    let (mut store, turn) = with_offered_turn();
    let ended = turn.abandon(AbandonCause::ProcessExited);
    store
        .apply(&ended.return_batch(&store.offered_in(T10)).unwrap())
        .unwrap();
    let ghost = OpenTurn::restore(T10, WORKER, None);
    let Settlement::Completed(proof) = ghost.settle(&end(Outcome::Completed, None)) else {
        panic!("domain cannot tell");
    };
    let forged = Mail::restore(
        MailId::new(1),
        MailRow {
            state: MailState::Offered(T10),
            ..row(&store, 1)
        },
    );
    let before = store.clone();
    let batch = proof.acknowledge(&[forged]).unwrap();
    assert_eq!(store.apply(&batch), Err(Refused::TurnRow(T10)));
    assert_eq!(store, before);

    // A redelivered mail restored without its mark.
    let unmarked = Mail::restore(
        MailId::new(2),
        MailRow {
            redelivered: false,
            ..row(&store, 2)
        },
    );
    let (_, batch) = OpenTurn::open(TurnId::new(11), WORKER, None, &[unmarked]).unwrap();
    assert_eq!(store.apply(&batch), Err(Refused::MailRow(MailId::new(2))));
    assert_eq!(store, before);
}

#[test]
fn the_redelivered_mark_survives_a_later_completion() {
    let (mut store, first) = with_offered_turn();
    store
        .apply(
            &first
                .abandon(AbandonCause::ProcessExited)
                .return_batch(&store.offered_in(T10))
                .unwrap(),
        )
        .unwrap();
    let t11 = TurnId::new(11);
    let (second, batch) = OpenTurn::open(t11, WORKER, None, &store.pending_for(WORKER)).unwrap();
    store.apply(&batch).unwrap();
    let Settlement::Completed(proof) = second.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    store
        .apply(&proof.acknowledge(&store.offered_in(t11)).unwrap())
        .unwrap();
    assert_eq!(row(&store, 1).state, MailState::Acknowledged(t11));
    assert!(row(&store, 1).redelivered);
}

#[test]
fn a_proof_acknowledges_no_mail_offered_in_another_workers_turn() {
    let (mut store, turn) = with_offered_turn();
    let other = ParticipantId::new(3);
    let t20 = TurnId::new(20);
    store.apply(&Mail::record(MailId::new(9), other).1).unwrap();
    let (_, batch) = OpenTurn::open(t20, other, None, &store.pending_for(other)).unwrap();
    store.apply(&batch).unwrap();

    let Settlement::Completed(proof) = turn.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    let mut mails = store.offered_in(T10);
    mails.push(store.mail(MailId::new(9)));
    assert_eq!(
        proof.acknowledge(&mails).unwrap_err(),
        MailError::NotOfferedInThisTurn(MailId::new(9), MailState::Offered(t20))
    );
}
