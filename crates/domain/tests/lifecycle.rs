//! The mail lifecycle through `domain`'s public API and the model store, one scenario per rule.

mod common;

use common::Store;
use descant_domain::batch::{MailRow, Refused, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, SessionId, TurnId};
use descant_domain::mail::{Mail, MailError, MailState};
use descant_domain::turn::{
    AbandonCause, OpenTurn, Outcome, ReportedEnd, Settlement, TurnError, UnfinishedReason,
};

const WORKER: ParticipantId = ParticipantId::new(1);
const HUMAN: ParticipantId = ParticipantId::new(2);
const T10: TurnId = TurnId::new(10);
const S1: SessionId = SessionId::new(1);
const S2: SessionId = SessionId::new(2);

fn end(outcome: Outcome, agent_turn: Option<&str>) -> ReportedEnd {
    ReportedEnd {
        agent_turn: agent_turn.map(AgentTurnId::new),
        outcome,
        failure: None,
    }
}

/// A store with mail 1 and 2 to the worker offered in turn 10.
fn with_offered_turn() -> (Store, OpenTurn) {
    let mut store = Store::default();
    for id in [1, 2] {
        store.record(MailId::new(id), WORKER);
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
    store.record(MailId::new(3), WORKER);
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
fn the_human_has_no_turns_without_a_session() {
    let mut store = Store::default();
    store.record(MailId::new(1), HUMAN);
    let pending = store.pending_for(HUMAN);
    let (_, batch) = OpenTurn::open(T10, HUMAN, None, &pending).unwrap();
    assert_eq!(store.apply(&batch), Err(Refused::NotAWorker(HUMAN)));
    // A session that does not attend the Human's participant gets no turn either.
    let (_, batch) = OpenTurn::open_attended(T10, HUMAN, S1, None, &pending).unwrap();
    assert_eq!(store.apply(&batch), Err(Refused::NotAttended(HUMAN)));
    assert_eq!(store.mails[&MailId::new(1)].state, MailState::Recorded);
}

/// A store where session 1 attends the Human's participant, with mail 1 to the Human offered in
/// turn 10, opened for that session and bound to the prompt `p1`.
fn with_attended_turn() -> (Store, OpenTurn) {
    let mut store = Store::default();
    store.record(MailId::new(1), HUMAN);
    store.attend(S1, Some(HUMAN), &[]).unwrap();
    let pending = store.pending_for(HUMAN);
    let (mut turn, batch) = OpenTurn::open_attended(T10, HUMAN, S1, None, &pending).unwrap();
    store.apply(&batch).unwrap();
    store
        .apply(&turn.bind(AgentTurnId::new("p1")).unwrap())
        .unwrap();
    (store, turn)
}

#[test]
fn an_attended_humans_turn_acknowledges_only_by_completing() {
    let (mut store, turn) = with_attended_turn();
    assert_eq!(turn.session(), Some(S1));
    let offered = store.offered_in(T10);
    let Settlement::Completed(proof) = turn.settle(&end(Outcome::Completed, Some("p1"))) else {
        panic!("its own prompt completes it")
    };
    store.apply(&proof.acknowledge(&offered).unwrap()).unwrap();
    assert_eq!(row(&store, 1).state, MailState::Acknowledged(T10));
}

#[test]
fn a_session_leaving_ends_its_turn_unfinished_and_cannot_leave_it_open() {
    let (mut store, turn) = with_attended_turn();
    let before = store.clone();
    assert_eq!(store.attend(S1, None, &[]), Err(Refused::OpenTurnLeft(T10)));
    // Replaced by another session, too.
    assert_eq!(
        store.attend(S2, Some(HUMAN), &[]),
        Err(Refused::OpenTurnLeft(T10))
    );
    assert_eq!(store, before);
    let ended = turn
        .abandon(AbandonCause::SessionLeft)
        .return_batch(&store.offered_in(T10))
        .unwrap();
    // A takeover, or leaving, never completes the turn it leaves behind.
    let twin = store.open_turn(T10);
    let Settlement::Completed(proof) = twin.settle(&end(Outcome::Completed, Some("p1"))) else {
        panic!("its own prompt completes it")
    };
    let completed = proof.acknowledge(&store.offered_in(T10)).unwrap();
    assert_eq!(
        store.attend(S2, Some(HUMAN), std::slice::from_ref(&completed)),
        Err(Refused::NotLeftBehind(Some(T10)))
    );
    assert_eq!(
        store.attend(S1, None, &[completed]),
        Err(Refused::NotLeftBehind(Some(T10)))
    );
    assert_eq!(store, before);
    // Nor ends a turn it does not leave behind: a worker's.
    store.record(MailId::new(5), WORKER);
    let w = TurnId::new(20);
    let (worker_turn, batch) = OpenTurn::open(w, WORKER, None, &store.pending_for(WORKER)).unwrap();
    store.apply(&batch).unwrap();
    let unrelated = worker_turn
        .abandon(AbandonCause::SessionLeft)
        .return_batch(&store.offered_in(w))
        .unwrap();
    // Nor ends the turn of a session that attends what it attended: no change, nothing left.
    let again = store.open_turn(T10).abandon(AbandonCause::SessionLeft);
    let again = again.return_batch(&store.offered_in(T10)).unwrap();
    assert_eq!(
        store.attend(S1, Some(HUMAN), &[again]),
        Err(Refused::NotLeftBehind(Some(T10)))
    );
    let with_worker = store.clone();
    assert_eq!(
        store.attend(S2, Some(HUMAN), &[unrelated, ended.clone()]),
        Err(Refused::NotLeftBehind(Some(w)))
    );
    assert_eq!(store, with_worker);
    store.attend(S2, Some(HUMAN), &[ended]).unwrap();
    assert_eq!(
        store.turns[&T10].1,
        TurnRow::Unfinished(UnfinishedReason::Abandoned(AbandonCause::SessionLeft))
    );
    let mail = row(&store, 1);
    assert_eq!((mail.state, mail.redelivered), (MailState::Recorded, true));
    assert_eq!(store.attended.get(&HUMAN), Some(&S2));
}

#[test]
fn a_humans_turn_restored_with_another_session_settles_nothing() {
    let (mut store, turn) = with_attended_turn();
    let twin = OpenTurn::restore_for(turn.id(), HUMAN, Some(S2), turn.agent_turn().cloned());
    let offered = store.offered_in(T10);
    let Settlement::Completed(proof) = twin.settle(&end(Outcome::Completed, Some("p1"))) else {
        panic!("its own prompt completes it")
    };
    let before = store.clone();
    assert_eq!(
        store.apply(&proof.acknowledge(&offered).unwrap()),
        Err(Refused::TurnRow(T10))
    );
    assert_eq!(store, before);
}

#[test]
fn a_turn_opens_with_all_of_its_workers_pending_mail() {
    let mut store = Store::default();
    for id in [1, 2] {
        store.record(MailId::new(id), WORKER);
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
    store.record(MailId::new(3), WORKER);
    assert_eq!(store.mails[&MailId::new(3)].state, MailState::Recorded);
}

#[test]
fn only_recorded_mail_for_the_turns_worker_is_offered() {
    let mut store = Store::default();
    store.record(MailId::new(1), HUMAN);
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
    store.record(MailId::new(9), other);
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
