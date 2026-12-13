//! Attended sessions in the store (FEAT-003/WP-001): registration, attendance, takeover and a
//! session's end, each one transaction with the batches that end the turns it leaves behind.

#![allow(clippy::too_many_lines)]

mod common;

use common::fixture;
use descant_domain::batch::{Batch, Refused, TurnRow};
use descant_domain::ids::{
    AgentTurnId, ClientId, ParticipantId, ParticipantKind, SessionId, TurnId,
};
use descant_domain::mail::{Body, Label, MailState};
use descant_domain::turn::{
    AbandonCause, OpenTurn, Outcome, ReportedEnd, Settlement, UnfinishedReason,
};
use descant_store::{NewMail, NewSession, Process, Store, StoreError};

fn session(store: &mut Store, id: &str) -> SessionId {
    store
        .register_session(&NewSession {
            agent: "claude-code",
            agent_session: Some(id),
            process: Some(Process {
                pid: 4242,
                start: 99,
                boot: 0xabc,
            }),
            directory: "/work",
            codex_home: None,
        })
        .unwrap()
}

#[test]
fn a_session_is_registered_open_and_attending_nothing() {
    let mut f = fixture();
    let s = session(&mut f.store, "a");
    let got = f.store.session(s).unwrap().unwrap();
    assert_eq!(got.agent, "claude-code");
    assert_eq!(got.agent_session.as_deref(), Some("a"));
    assert_eq!(
        got.process,
        Some(Process {
            pid: 4242,
            start: 99,
            boot: 0xabc
        })
    );
    assert_eq!((got.ended, got.attends), (None, None));
    // One open session per agent and session id.
    assert!(matches!(
        f.store.register_session(&NewSession {
            agent: "claude-code",
            agent_session: Some("a"),
            process: None,
            directory: "/",
            codex_home: None,
        }),
        Err(StoreError::Database(_))
    ));
}

/// Given `batch`, both `taker` taking `participant` and the end of `ender` are refused as not
/// ending a turn they leave behind, naming `turn`.
fn not_left_behind(
    store: &mut Store,
    (taker, participant): (SessionId, ParticipantId),
    ender: SessionId,
    batch: &Batch,
    turn: TurnId,
) {
    let attend = store
        .attend(taker, Some(participant), std::slice::from_ref(batch))
        .map(|_| ());
    let end = store.end_session(ender, "SessionEnd", std::slice::from_ref(batch));
    for refused in [attend, end] {
        assert!(
            matches!(
                refused,
                Err(StoreError::Refused(Refused::NotLeftBehind(Some(t)))) if t == turn
            ),
            "{refused:?}"
        );
    }
}

#[test]
fn a_newer_session_takes_the_participant_and_the_older_ones_turn_ends_with_it() {
    let mut f = fixture();
    let (old, new) = (session(&mut f.store, "old"), session(&mut f.store, "new"));
    assert_eq!(f.store.attend(old, Some(f.human), &[]).unwrap(), None);
    f.store
        .send(&NewMail {
            team: f.team,
            sender: f.worker,
            recipient: f.human,
            client_id: ClientId::new("c1"),
            body: Body::new("hello"),
            label: Label::default(),
        })
        .unwrap();
    let pending = f.store.pending_for(f.human).unwrap();
    let id = f.store.next_turn_id().unwrap();
    let (mut turn, batch) = OpenTurn::open_attended(id, f.human, old, None, &pending).unwrap();
    f.store.apply(&batch).unwrap();
    f.store
        .apply(&turn.bind(AgentTurnId::new("p1")).unwrap())
        .unwrap();
    assert_eq!(f.store.turn_session(id).unwrap(), Some(old));
    assert_eq!(
        f.store.open_turn_of(f.human).unwrap().unwrap().session(),
        Some(old)
    );

    // Without ending the older session's turn, the takeover is refused and changes nothing.
    assert!(matches!(
        f.store.attend(new, Some(f.human), &[]),
        Err(StoreError::Refused(Refused::OpenTurnLeft(t))) if t == id
    ));
    assert_eq!(f.store.attended_by(f.human).unwrap(), Some(old));

    let offered = f.store.offered_in(id).unwrap();
    // Nor does a takeover or a session's end complete the turn it leaves behind.
    let twin = f.store.open_turn_of(f.human).unwrap().unwrap();
    let Settlement::Completed(proof) = twin.settle(&ReportedEnd {
        agent_turn: Some(AgentTurnId::new("p1")),
        outcome: Outcome::Completed,
        failure: None,
    }) else {
        panic!("its own prompt completes it")
    };
    let completed = proof.acknowledge(&offered).unwrap();
    not_left_behind(&mut f.store, (new, f.human), old, &completed, id);
    // Nor does attending again what a session attends end its turn: nothing is left behind.
    let own = f.store.open_turn_of(f.human).unwrap().unwrap();
    let own = own
        .abandon(AbandonCause::SessionLeft)
        .return_batch(&offered)
        .unwrap();
    assert!(matches!(
        f.store.attend(old, Some(f.human), std::slice::from_ref(&own)),
        Err(StoreError::Refused(Refused::NotLeftBehind(Some(t)))) if t == id
    ));
    assert_eq!(
        f.store.offered_in(id).unwrap().len(),
        1,
        "nothing was acknowledged"
    );
    // Nor ends a turn it does not leave behind: a worker's.
    f.store
        .send(&NewMail {
            team: f.team,
            sender: f.human,
            recipient: f.worker,
            client_id: ClientId::new("c2"),
            body: Body::new("work"),
            label: Label::default(),
        })
        .unwrap();
    let w = f.store.next_turn_id().unwrap();
    let pending = f.store.pending_for(f.worker).unwrap();
    let (worker_turn, batch) = OpenTurn::open(w, f.worker, None, &pending).unwrap();
    f.store.apply(&batch).unwrap();
    let worker_offered = f.store.offered_in(w).unwrap();
    let unrelated = worker_turn
        .abandon(AbandonCause::SessionLeft)
        .return_batch(&worker_offered)
        .unwrap();
    not_left_behind(&mut f.store, (new, f.human), new, &unrelated, w);
    assert!(matches!(
        f.store.turn(w).unwrap(),
        Some((_, TurnRow::Open(_)))
    ));
    let ended = turn
        .abandon(AbandonCause::SessionLeft)
        .return_batch(&offered)
        .unwrap();
    assert_eq!(
        f.store.attend(new, Some(f.human), &[ended]).unwrap(),
        Some(old)
    );
    assert_eq!(f.store.attended_by(f.human).unwrap(), Some(new));
    assert_eq!(f.store.session(old).unwrap().unwrap().attends, None);
    assert_eq!(
        f.store.turn(id).unwrap().unwrap().1,
        TurnRow::Unfinished(UnfinishedReason::Abandoned(AbandonCause::SessionLeft))
    );
    let mail = f.store.pending_for(f.human).unwrap();
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].row().state, MailState::Recorded);
    assert!(mail[0].row().redelivered);

    // The displaced session's turns are refused from now on.
    let next = f.store.next_turn_id().unwrap();
    let (_, batch) = OpenTurn::open_attended(next, f.human, old, None, &mail).unwrap();
    assert!(matches!(
        f.store.apply(&batch),
        Err(StoreError::Refused(Refused::NotAttended(p))) if p == f.human
    ));
}

#[test]
fn a_session_ends_and_attends_nothing_again() {
    let mut f = fixture();
    let s = session(&mut f.store, "a");
    f.store.attend(s, Some(f.human), &[]).unwrap();
    f.store.end_session(s, "SessionEnd", &[]).unwrap();
    let got = f.store.session(s).unwrap().unwrap();
    assert_eq!(got.attends, None);
    assert_eq!(got.ended.map(|(_, why)| why).as_deref(), Some("SessionEnd"));
    assert_eq!(f.store.attended_by(f.human).unwrap(), None);
    assert!(matches!(
        f.store.attend(s, Some(f.human), &[]),
        Err(StoreError::NoOpenSession(id)) if id == s
    ));
    assert!(matches!(
        f.store.end_session(s, "again", &[]),
        Err(StoreError::NoOpenSession(_))
    ));
    // Its agent session id is free for a new session.
    session(&mut f.store, "a");
}

#[test]
fn only_a_humans_participant_of_an_open_team_is_attended() {
    let mut f = fixture();
    let s = session(&mut f.store, "a");
    assert!(matches!(
        f.store.attend(s, Some(f.worker), &[]),
        Err(StoreError::NotHuman(p)) if p == f.worker
    ));
    assert!(matches!(
        f.store.attend(SessionId::new(99), Some(f.human), &[]),
        Err(StoreError::NoOpenSession(_))
    ));
    f.store.close_team(f.team).unwrap();
    assert!(matches!(
        f.store.attend(s, Some(f.human), &[]),
        Err(StoreError::TeamClosed)
    ));
    assert_eq!(f.store.attended_by(f.human).unwrap(), None);
}

#[test]
fn a_session_attends_one_team_at_a_time() {
    let mut f = fixture();
    let s = session(&mut f.store, "a");
    let other = f.store.create_team("u", "lead-peer", "", "/").unwrap();
    let other_human = f
        .store
        .add_participant(other, "human", ParticipantKind::Human)
        .unwrap();
    f.store.attend(s, Some(f.human), &[]).unwrap();
    f.store.attend(s, Some(other_human), &[]).unwrap();
    assert_eq!(f.store.attended_by(f.human).unwrap(), None);
    assert_eq!(f.store.attended_by(other_human).unwrap(), Some(s));
    f.store.attend(s, None, &[]).unwrap();
    assert_eq!(f.store.session(s).unwrap().unwrap().attends, None);
}

/// A new session in the old one's process takes its place in one transaction: without the end
/// of the old one's turn nothing changes, not even the registration; with it, the new session
/// attends, the old one has ended, and the turn's end is in the team's record.
#[test]
fn a_session_started_anew_takes_the_place_of_the_one_before_whole() {
    let mut f = fixture();
    let old = session(&mut f.store, "old");
    f.store.attend(old, Some(f.human), &[]).unwrap();
    f.store
        .send(&NewMail {
            team: f.team,
            sender: f.worker,
            recipient: f.human,
            client_id: ClientId::new("c1"),
            body: Body::new("hello"),
            label: Label::default(),
        })
        .unwrap();
    let pending = f.store.pending_for(f.human).unwrap();
    let id = f.store.next_turn_id().unwrap();
    let (_, batch) = OpenTurn::open_attended(id, f.human, old, None, &pending).unwrap();
    f.store.apply(&batch).unwrap();
    let new = NewSession {
        agent: "claude-code",
        agent_session: Some("new"),
        process: None,
        directory: "/work",
        codex_home: None,
    };
    assert!(matches!(
        f.store.succeed(old, &new, &[]),
        Err(StoreError::Refused(Refused::OpenTurnLeft(t))) if t == id
    ));
    assert_eq!(f.store.open_session("claude-code", "new").unwrap(), None);
    assert_eq!(f.store.attended_by(f.human).unwrap(), Some(old));

    let turn = f.store.open_turn_of(f.human).unwrap().unwrap();
    let offered = f.store.offered_in(id).unwrap();
    let ending = turn
        .abandon(AbandonCause::SessionLeft)
        .return_batch(&offered)
        .unwrap();
    let anew = f.store.succeed(old, &new, &[ending]).unwrap();
    assert_eq!(f.store.attended_by(f.human).unwrap(), Some(anew));
    assert!(f.store.session(old).unwrap().unwrap().ended.is_some());
    assert!(f.store.open_turn_of(f.human).unwrap().is_none());
    assert_eq!(f.store.pending_for(f.human).unwrap().len(), 1);
    let ended = format!("turn {} ended unfinished", id.get());
    assert!(
        f.store
            .records(f.team)
            .unwrap()
            .iter()
            .any(|r| r.kind == descant_store::RecordKind::Abandoned && r.detail.starts_with(&ended))
    );
    // The one before is known as succeeded in its process; a session ended otherwise is not.
    let process = f.store.session(old).unwrap().unwrap().process;
    assert!(process.is_some());
    assert_eq!(f.store.succeeded_in("claude-code", "old").unwrap(), process);
    f.store.end_session(anew, "SessionEnd", &[]).unwrap();
    assert_eq!(f.store.succeeded_in("claude-code", "new").unwrap(), None);
}
