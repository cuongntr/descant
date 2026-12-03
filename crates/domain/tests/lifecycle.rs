//! The mail lifecycle through `domain`'s public API, one scenario per rule.

use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, TurnId};
use descant_domain::mail::{Mail, MailError, MailState};
use descant_domain::turn::{
    AbandonCause, Expected, OpenTurn, Outcome, ReportedEnd, Settlement, TurnChange, TurnError,
};

const WORKER: ParticipantId = ParticipantId::new(1);
const OTHER: ParticipantId = ParticipantId::new(2);

fn end(outcome: Outcome, agent_turn: Option<&str>) -> ReportedEnd {
    ReportedEnd {
        agent_turn: agent_turn.map(AgentTurnId::new),
        outcome,
    }
}

fn offered(mail: &Mail, turn: &OpenTurn) -> Mail {
    mail.offer(turn).expect("offer").applied()
}

#[test]
fn a_completed_turn_acknowledges_its_batch() {
    let (mail, t) = Mail::record(MailId::new(1), WORKER);
    assert_eq!(t.new_state(), MailState::Recorded);
    let (turn, opened) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    assert_eq!(opened.change(), &TurnChange::Opened);
    let mail = offered(&mail, &turn);
    assert_eq!(mail.state(), MailState::Offered(TurnId::new(10)));

    let Settlement::Completed(done, transition) = turn.settle(&end(Outcome::Completed, None))
    else {
        panic!("expected completed");
    };
    assert_eq!(transition.change(), &TurnChange::Completed);
    let ack = mail.acknowledge(&done).unwrap();
    assert_eq!(ack.new_state(), MailState::Acknowledged(TurnId::new(10)));
    assert_eq!(ack.turn_id(), Some(TurnId::new(10)));
}

#[test]
fn an_unfinished_turn_returns_its_batch_marked_redelivered() {
    for outcome in [Outcome::Interrupted, Outcome::Failed] {
        let (mail, _) = Mail::record(MailId::new(1), WORKER);
        let (turn, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
        let mail = offered(&mail, &turn);
        let Settlement::Unfinished(ended, _) = turn.settle(&end(outcome, None)) else {
            panic!("expected unfinished for {outcome:?}");
        };
        let back = mail.return_to_pending(&ended).unwrap();
        assert_eq!(back.new_state(), MailState::Recorded);
        assert!(back.redelivered());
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
        let (mail, _) = Mail::record(MailId::new(1), WORKER);
        let (turn, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
        let mail = offered(&mail, &turn);
        let (ended, _) = turn.abandon(cause);
        assert!(mail.return_to_pending(&ended).unwrap().redelivered());
    }
}

#[test]
fn a_bound_turn_takes_only_an_end_with_its_own_agent_id() {
    let (mut turn, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    let bound = turn.bind(AgentTurnId::new("codex-a")).unwrap();
    assert_eq!(
        bound.change(),
        &TurnChange::Bound(AgentTurnId::new("codex-a"))
    );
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
    assert!(matches!(
        turn.settle(&end(Outcome::Completed, Some("codex-a"))),
        Settlement::Completed(..)
    ));
}

#[test]
fn an_unbound_turn_refuses_an_end_that_names_some_agent_turn() {
    let (turn, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    assert!(matches!(
        turn.settle(&end(Outcome::Completed, Some("x"))),
        Settlement::Stray(_)
    ));
}

#[test]
fn a_worker_has_at_most_one_open_turn() {
    let (first, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    let second = OpenTurn::open(TurnId::new(11), WORKER, Some(&first));
    assert_eq!(second.unwrap_err(), TurnError::AlreadyOpen(TurnId::new(10)));
}

#[test]
fn the_proof_of_another_turn_acknowledges_nothing() {
    let (mail, _) = Mail::record(MailId::new(1), WORKER);
    let (old, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    let Settlement::Completed(old_proof, _) = old.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    let (turn, _) = OpenTurn::open(TurnId::new(11), WORKER, None).unwrap();
    let mail = offered(&mail, &turn);
    assert_eq!(
        mail.acknowledge(&old_proof),
        Err(MailError::NotOfferedInThisTurn(MailState::Offered(
            TurnId::new(11)
        )))
    );
}

#[test]
fn a_mail_that_was_never_offered_cannot_be_acknowledged() {
    let (mail, _) = Mail::record(MailId::new(1), WORKER);
    let (turn, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    let Settlement::Completed(proof, _) = turn.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    assert!(matches!(
        mail.acknowledge(&proof),
        Err(MailError::NotOfferedInThisTurn(_))
    ));
}

#[test]
fn only_a_recorded_mail_for_the_turns_worker_is_offered() {
    let (turn, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    let (theirs, _) = Mail::record(MailId::new(1), OTHER);
    assert_eq!(theirs.offer(&turn), Err(MailError::NotTheRecipient));
    let (mine, _) = Mail::record(MailId::new(2), WORKER);
    let mine = offered(&mine, &turn);
    assert!(matches!(mine.offer(&turn), Err(MailError::NotRecorded(_))));
}

#[test]
fn the_redelivered_mark_survives_a_later_completion() {
    let (mail, _) = Mail::record(MailId::new(1), WORKER);
    let (first, _) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    let mail = offered(&mail, &first);
    let (ended, _) = first.abandon(AbandonCause::ProcessExited);
    let mail = mail.return_to_pending(&ended).unwrap().applied();
    let (second, _) = OpenTurn::open(TurnId::new(11), WORKER, None).unwrap();
    let mail = offered(&mail, &second);
    assert!(mail.redelivered());
    let Settlement::Completed(proof, _) = second.settle(&end(Outcome::Completed, None)) else {
        panic!("expected completed");
    };
    let ack = mail.acknowledge(&proof).unwrap();
    assert!(ack.redelivered());
}

#[test]
fn every_transition_names_the_state_it_replaces() {
    let (mail, recorded) = Mail::record(MailId::new(1), WORKER);
    assert_eq!(recorded.previous_state(), None);
    let (mut turn, opened) = OpenTurn::open(TurnId::new(10), WORKER, None).unwrap();
    assert_eq!(opened.expected(), &Expected::Absent);
    let offer = mail.offer(&turn).unwrap();
    assert_eq!(offer.previous_state(), Some(MailState::Recorded));
    let bound = turn.bind(AgentTurnId::new("a")).unwrap();
    assert_eq!(bound.expected(), &Expected::Open(None));
    let Settlement::Completed(proof, done) = turn.settle(&end(Outcome::Completed, Some("a")))
    else {
        panic!("expected completed");
    };
    assert_eq!(
        done.expected(),
        &Expected::Open(Some(AgentTurnId::new("a")))
    );
    let ack = offer.applied().acknowledge(&proof).unwrap();
    assert_eq!(
        ack.previous_state(),
        Some(MailState::Offered(TurnId::new(10)))
    );
}
