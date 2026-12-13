//! Property tests on the mail lifecycle (FEAT-002 design, "Verification").
//!
//! Random sequences of operations go through `domain`'s public API into the model store of
//! `common`, which applies batches with the store's write rule. The sequences include ends that
//! name the wrong turn, turns restored as open after they ended or without their binding, and
//! mail restored with a state, recipient or mark its row does not hold. After every step:
//!
//! 1. an acknowledged mail was offered in a turn that completed, and acknowledged in that turn;
//!    a turn completes only on an end that says completed and names the turn;
//! 2. no mail disappears, and mail to the Human moves only in turns opened for a session that
//!    attended the Human's participant then;
//! 3. a mail is marked redelivered exactly when a turn it was offered in ended unfinished;
//! 4. an offered mail is offered in an open turn;
//! 5. after a turn opens, no recorded mail to the worker is left behind;
//! 6. a batch built from a wrongly restored value, or that opens a turn for the Human with no
//!    session or a session not attending it, or without all of the pending mail, is refused and
//!    changes nothing;
//! 7. a turn of the Human's participant is open only while its session attends the participant:
//!    a session leaving, or replaced by another, ends its turn unfinished in the same change,
//!    and a change of attendance that would leave the turn open is refused (FEAT-003).

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::Store;
use descant_domain::batch::{MailRow, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, SessionId, TurnId};
use descant_domain::mail::{Mail, MailState};
use descant_domain::turn::{AbandonCause, OpenTurn, Outcome, ReportedEnd, Settlement};
use proptest::prelude::*;

const WORKER: ParticipantId = ParticipantId::new(1);
const HUMAN: ParticipantId = ParticipantId::new(2);
const S1: SessionId = SessionId::new(1);
const S2: SessionId = SessionId::new(2);

#[derive(Debug, Clone)]
enum Op {
    Record {
        to_worker: bool,
    },
    Open,
    Bind,
    Report {
        outcome: Outcome,
        id: IdChoice,
    },
    Abandon(AbandonCause),
    Forge(Forgery),
    /// A session attends the Human's participant, replacing the one attending it.
    Attend(SessionId),
    /// The attending session stops attending.
    Leave,
    /// A turn opened for the attending session, bound to the agent's prompt id.
    OpenHuman,
    /// The agent's end for the Human's turn, naming it or another prompt.
    ReportHuman {
        outcome: Outcome,
        own: bool,
    },
}

#[derive(Debug, Clone, Copy)]
enum IdChoice {
    Own,
    Other,
    Missing,
}

#[derive(Debug, Clone, Copy)]
enum Forgery {
    /// An ended turn restored as open, settled completed.
    EndedTurnReopened,
    /// The open, bound turn restored unbound, settled with no agent id.
    BindingDropped,
    /// A recorded mail restored as offered in the open turn, acknowledged with it.
    MailClaimedOffered,
    /// A mail to the Human restored as the worker's, offered when a turn opens.
    RecipientChanged,
    /// A redelivered mail restored without its mark, offered when a turn opens.
    MarkDropped,
    /// A turn opened for the Human with the Human's pending mail.
    HumanTurn,
    /// A turn opened without one of the worker's pending mails.
    PendingOmitted,
    /// A turn opened for the Human for a session that does not attend it.
    UnattendedSession,
    /// The attending session leaves while its turn stays open.
    LeaveWithTurnOpen,
    /// The Human's open turn restored with another session, settled completed.
    SessionSwapped,
}

fn op() -> impl Strategy<Value = Op> {
    let outcome = prop_oneof![
        Just(Outcome::Completed),
        Just(Outcome::Interrupted),
        Just(Outcome::Failed)
    ];
    let id = prop_oneof![
        Just(IdChoice::Own),
        Just(IdChoice::Other),
        Just(IdChoice::Missing)
    ];
    let cause = prop_oneof![
        Just(AbandonCause::ProcessExited),
        Just(AbandonCause::DaemonRestarted),
        Just(AbandonCause::WriteFailed),
        Just(AbandonCause::StartFailed)
    ];
    let forgery = prop_oneof![
        Just(Forgery::EndedTurnReopened),
        Just(Forgery::BindingDropped),
        Just(Forgery::MailClaimedOffered),
        Just(Forgery::RecipientChanged),
        Just(Forgery::MarkDropped),
        Just(Forgery::HumanTurn),
        Just(Forgery::PendingOmitted),
        Just(Forgery::UnattendedSession),
        Just(Forgery::LeaveWithTurnOpen),
        Just(Forgery::SessionSwapped)
    ];
    let session = prop_oneof![Just(S1), Just(S2)];
    prop_oneof![
        3 => any::<bool>().prop_map(|to_worker| Op::Record { to_worker }),
        3 => Just(Op::Open),
        2 => Just(Op::Bind),
        4 => (outcome, id).prop_map(|(outcome, id)| Op::Report { outcome, id }),
        1 => cause.prop_map(Op::Abandon),
        3 => forgery.prop_map(Op::Forge),
        2 => session.prop_map(Op::Attend),
        1 => Just(Op::Leave),
        3 => Just(Op::OpenHuman),
        3 => (outcome_again(), any::<bool>()).prop_map(|(outcome, own)| Op::ReportHuman { outcome, own }),
    ]
}

fn outcome_again() -> impl Strategy<Value = Outcome> {
    prop_oneof![
        2 => Just(Outcome::Completed),
        1 => Just(Outcome::Interrupted),
        1 => Just(Outcome::Failed)
    ]
}

fn end(agent_turn: Option<AgentTurnId>, outcome: Outcome) -> ReportedEnd {
    ReportedEnd {
        agent_turn,
        outcome,
        failure: None,
    }
}

#[derive(Default)]
struct World {
    store: Store,
    open: Option<OpenTurn>,
    /// The Human's participant's open turn, for the attending session.
    human_open: Option<OpenTurn>,
    /// The session attending the Human's participant.
    attending: Option<SessionId>,
    /// Turns opened for a session, with that session; mail to the Human moves only in these.
    session_turns: BTreeMap<TurnId, SessionId>,
    next_mail: u64,
    next_turn: u64,
    /// Turns in which each mail was offered, as seen in applied batches.
    offered_in: BTreeMap<MailId, BTreeSet<TurnId>>,
    /// Turns the test gave a genuine completed end naming the turn.
    truly_completed: BTreeSet<TurnId>,
    /// Forged batches the store refused, by kind.
    refused: BTreeMap<String, usize>,
}

impl World {
    fn apply(&mut self, batch: &descant_domain::batch::Batch) {
        self.store
            .apply(batch)
            .expect("a batch built from the store's rows applies");
        self.track(batch);
    }

    fn track(&mut self, batch: &descant_domain::batch::Batch) {
        for change in batch.mails() {
            if let MailState::Offered(turn) = change.next().state {
                self.offered_in
                    .entry(change.mail())
                    .or_default()
                    .insert(turn);
            }
        }
    }

    /// A forged batch must be refused and change nothing.
    fn refuse(&mut self, batch: &descant_domain::batch::Batch, what: Forgery) {
        let before = self.store.clone();
        assert!(
            self.store.apply(batch).is_err(),
            "the store applied a batch from {what:?}"
        );
        *self.refused.entry(format!("{what:?}")).or_default() += 1;
        assert_eq!(
            self.store, before,
            "a refused batch from {what:?} changed the store"
        );
    }

    fn step(&mut self, op: &Op) {
        match op {
            Op::Record { to_worker } => {
                self.next_mail += 1;
                let to = if *to_worker { WORKER } else { HUMAN };
                self.store.record(MailId::new(self.next_mail), to);
            }
            Op::Open => self.open_turn(&[]),
            Op::Bind => {
                let Some(turn) = self.open.as_mut() else {
                    return;
                };
                let agent = AgentTurnId::new(format!("agent-{}", turn.id().get()));
                if let Ok(batch) = turn.bind(agent) {
                    self.apply(&batch);
                }
            }
            Op::Report { outcome, id } => self.report(*outcome, *id),
            Op::Abandon(cause) => {
                let Some(turn) = self.open.take() else { return };
                let turn_id = turn.id();
                let ended = turn.abandon(*cause);
                let batch = ended
                    .return_batch(&self.store.offered_in(turn_id))
                    .expect("return");
                self.apply(&batch);
            }
            Op::Forge(what) => self.forge(*what),
            Op::Attend(session) => self.attend(Some(*session)),
            Op::Leave => self.attend(None),
            Op::OpenHuman => self.open_human(),
            Op::ReportHuman { outcome, own } => self.report_human(*outcome, *own),
        }
    }

    /// `session` attends (or, with `None`, the attending one leaves); the turn left behind ends
    /// unfinished in the same change.
    fn attend(&mut self, session: Option<SessionId>) {
        let Some(mover) = session.or(self.attending) else {
            return;
        };
        if session.is_some() && session == self.attending {
            return;
        }
        let ending = self.end_human_turn();
        // A new session takes the participant; with `None`, the attending one leaves it.
        let target = session.map(|_| HUMAN);
        self.store
            .attend(mover, target, &ending)
            .expect("a change of attendance that ends the turn applies");
        for batch in &ending {
            self.track(batch);
        }
        self.attending = session;
    }

    fn end_human_turn(&mut self) -> Vec<descant_domain::batch::Batch> {
        let Some(turn) = self.human_open.take() else {
            return Vec::new();
        };
        let offered = self.store.offered_in(turn.id());
        vec![
            turn.abandon(AbandonCause::SessionLeft)
                .return_batch(&offered)
                .expect("return"),
        ]
    }

    fn open_human(&mut self) {
        let Some(session) = self.attending else {
            return;
        };
        if self.human_open.is_some() {
            return;
        }
        self.next_turn += 1;
        let id = TurnId::new(self.next_turn);
        let pending = self.store.pending_for(HUMAN);
        let (mut turn, batch) =
            OpenTurn::open_attended(id, HUMAN, session, None, &pending).expect("open");
        self.apply(&batch);
        self.session_turns.insert(id, session);
        let bound = turn
            .bind(AgentTurnId::new(format!("prompt-{}", id.get())))
            .expect("bind");
        self.apply(&bound);
        assert!(
            self.store.pending_for(HUMAN).is_empty(),
            "the Human's mail was left behind"
        );
        self.human_open = Some(turn);
    }

    fn report_human(&mut self, outcome: Outcome, own: bool) {
        let Some(turn) = self.human_open.take() else {
            return;
        };
        let agent_turn = if own {
            turn.agent_turn().cloned()
        } else {
            Some(AgentTurnId::new("another-prompt"))
        };
        let turn_id = turn.id();
        let offered = self.store.offered_in(turn_id);
        match turn.settle(&end(agent_turn, outcome)) {
            Settlement::Completed(proof) => {
                assert!(own && outcome == Outcome::Completed);
                self.truly_completed.insert(turn_id);
                self.apply(&proof.acknowledge(&offered).expect("ack offered mail"));
            }
            Settlement::Unfinished(ended) => {
                assert!(own && outcome != Outcome::Completed);
                self.apply(&ended.return_batch(&offered).expect("return"));
            }
            Settlement::Stray(turn) => {
                assert!(!own, "a matching end was called stray");
                self.human_open = Some(turn);
            }
        }
    }

    fn open_turn(&mut self, extra: &[Mail]) {
        self.next_turn += 1;
        let mut pending = self.store.pending_for(WORKER);
        pending.extend_from_slice(extra);
        let opened = OpenTurn::open(
            TurnId::new(self.next_turn),
            WORKER,
            self.open.as_ref(),
            &pending,
        );
        let Ok((turn, batch)) = opened else {
            assert!(self.open.is_some(), "open refused with no open turn");
            return;
        };
        self.apply(&batch);
        assert!(
            self.store.pending_for(WORKER).is_empty(),
            "a worker's mail was left behind"
        );
        self.open = Some(turn);
    }

    fn report(&mut self, outcome: Outcome, id: IdChoice) {
        let Some(turn) = self.open.take() else { return };
        let agent_turn = match id {
            IdChoice::Own => turn.agent_turn().cloned(),
            IdChoice::Other => Some(AgentTurnId::new("someone-else")),
            IdChoice::Missing => None,
        };
        let applies = agent_turn.as_ref() == turn.agent_turn();
        let turn_id = turn.id();
        let offered = self.store.offered_in(turn_id);
        match turn.settle(&end(agent_turn, outcome)) {
            Settlement::Completed(proof) => {
                assert!(applies && outcome == Outcome::Completed);
                self.truly_completed.insert(turn_id);
                self.apply(&proof.acknowledge(&offered).expect("ack offered mail"));
            }
            Settlement::Unfinished(ended) => {
                assert!(applies && outcome != Outcome::Completed);
                self.apply(&ended.return_batch(&offered).expect("return"));
            }
            Settlement::Stray(turn) => {
                assert!(!applies, "a matching end was called stray");
                self.open = Some(turn);
            }
        }
    }

    fn forge(&mut self, what: Forgery) {
        match what {
            Forgery::EndedTurnReopened | Forgery::BindingDropped | Forgery::MailClaimedOffered => {
                self.forge_settlement(what);
            }
            Forgery::HumanTurn
            | Forgery::PendingOmitted
            | Forgery::RecipientChanged
            | Forgery::MarkDropped => self.forge_opening(what),
            Forgery::UnattendedSession | Forgery::LeaveWithTurnOpen | Forgery::SessionSwapped => {
                self.forge_attended(what);
            }
        }
    }

    /// Forgeries about sessions and the Human's turns.
    fn forge_attended(&mut self, what: Forgery) {
        match what {
            Forgery::UnattendedSession => {
                if self.human_open.is_some() {
                    return;
                }
                let stranger = if self.attending == Some(S1) { S2 } else { S1 };
                self.next_turn += 1;
                let pending = self.store.pending_for(HUMAN);
                let (_, batch) = OpenTurn::open_attended(
                    TurnId::new(self.next_turn),
                    HUMAN,
                    stranger,
                    None,
                    &pending,
                )
                .expect("domain cannot tell");
                self.refuse(&batch, what);
            }
            Forgery::LeaveWithTurnOpen => {
                let (Some(session), Some(_)) = (self.attending, self.human_open.as_ref()) else {
                    return;
                };
                let before = self.store.clone();
                assert!(
                    self.store.attend(session, None, &[]).is_err(),
                    "a session left with its turn open"
                );
                assert_eq!(
                    self.store, before,
                    "a refused change of attendance changed the store"
                );
                *self.refused.entry(format!("{what:?}")).or_default() += 1;
            }
            Forgery::SessionSwapped => {
                let Some(open) = self.human_open.as_ref() else {
                    return;
                };
                let other = if open.session() == Some(S1) { S2 } else { S1 };
                let twin = OpenTurn::restore_for(
                    open.id(),
                    HUMAN,
                    Some(other),
                    open.agent_turn().cloned(),
                );
                let offered = self.store.offered_in(open.id());
                let agent = twin.agent_turn().cloned();
                let Settlement::Completed(proof) = twin.settle(&end(agent, Outcome::Completed))
                else {
                    unreachable!("its own id completes it")
                };
                self.refuse(&proof.acknowledge(&offered).expect("offered"), what);
            }
            _ => unreachable!("not a session forgery"),
        }
    }

    /// Settlements built from a turn or mail restored wrongly.
    fn forge_settlement(&mut self, what: Forgery) {
        match what {
            Forgery::EndedTurnReopened => {
                let ended = self.store.turns.iter().find_map(|(id, (_, row))| {
                    matches!(row, TurnRow::Completed | TurnRow::Unfinished(_)).then_some(*id)
                });
                let Some(turn) = ended else { return };
                let ghost = OpenTurn::restore(turn, WORKER, None);
                let Settlement::Completed(proof) = ghost.settle(&end(None, Outcome::Completed))
                else {
                    unreachable!("an unbound turn takes an end with no id")
                };
                self.refuse(&proof.acknowledge(&[]).expect("empty"), what);
            }
            Forgery::BindingDropped => {
                let Some(open) = self.open.as_ref() else {
                    return;
                };
                if open.agent_turn().is_none() {
                    return;
                }
                let twin = OpenTurn::restore(open.id(), WORKER, None);
                let offered = self.store.offered_in(open.id());
                let Settlement::Completed(proof) = twin.settle(&end(None, Outcome::Completed))
                else {
                    unreachable!("an unbound turn takes an end with no id")
                };
                self.refuse(&proof.acknowledge(&offered).expect("offered"), what);
            }
            Forgery::MailClaimedOffered => {
                let Some(open) = self.open.as_ref() else {
                    return;
                };
                let Some(victim) = self.store.pending_for(WORKER).first().map(Mail::id) else {
                    return;
                };
                let turn = open.id();
                let row = self.store.mails[&victim];
                let forged = Mail::restore(
                    victim,
                    MailRow {
                        state: MailState::Offered(turn),
                        ..row
                    },
                );
                let mut offered = self.store.offered_in(turn);
                offered.push(forged);
                let twin = self.store.open_turn(turn);
                let agent = twin.agent_turn().cloned();
                let Settlement::Completed(proof) = twin.settle(&end(agent, Outcome::Completed))
                else {
                    unreachable!("its own id completes it")
                };
                self.refuse(
                    &proof.acknowledge(&offered).expect("domain cannot tell"),
                    what,
                );
            }
            Forgery::HumanTurn
            | Forgery::PendingOmitted
            | Forgery::RecipientChanged
            | Forgery::MarkDropped
            | Forgery::UnattendedSession
            | Forgery::LeaveWithTurnOpen
            | Forgery::SessionSwapped => unreachable!("not a settlement forgery"),
        }
    }

    /// Turn openings for the wrong participant, with mail left out, or with mail restored wrongly.
    fn forge_opening(&mut self, what: Forgery) {
        match what {
            Forgery::EndedTurnReopened
            | Forgery::BindingDropped
            | Forgery::MailClaimedOffered
            | Forgery::UnattendedSession
            | Forgery::LeaveWithTurnOpen
            | Forgery::SessionSwapped => unreachable!("not an opening forgery"),
            Forgery::HumanTurn => {
                let pending = self.store.pending_for(HUMAN);
                if pending.is_empty() {
                    return;
                }
                self.next_turn += 1;
                let (_, batch) = OpenTurn::open(TurnId::new(self.next_turn), HUMAN, None, &pending)
                    .expect("domain cannot tell");
                self.refuse(&batch, what);
            }
            Forgery::PendingOmitted => {
                let mut pending = self.store.pending_for(WORKER);
                if self.open.is_some() || pending.pop().is_none() {
                    return;
                }
                self.next_turn += 1;
                let (_, batch) =
                    OpenTurn::open(TurnId::new(self.next_turn), WORKER, None, &pending)
                        .expect("domain cannot tell");
                self.refuse(&batch, what);
            }
            Forgery::RecipientChanged | Forgery::MarkDropped => {
                if self.open.is_some() {
                    return;
                }
                let victim = self.store.mails.iter().find_map(|(id, row)| {
                    let fits = row.state == MailState::Recorded
                        && match what {
                            Forgery::RecipientChanged => row.recipient == HUMAN,
                            _ => row.recipient == WORKER && row.redelivered,
                        };
                    fits.then_some((*id, *row))
                });
                let Some((id, row)) = victim else { return };
                let forged = match what {
                    Forgery::RecipientChanged => MailRow {
                        recipient: WORKER,
                        ..row
                    },
                    _ => MailRow {
                        redelivered: false,
                        ..row
                    },
                };
                let mut pending: Vec<Mail> = self
                    .store
                    .pending_for(WORKER)
                    .into_iter()
                    .filter(|m| m.id() != id)
                    .collect();
                pending.push(Mail::restore(id, forged));
                self.next_turn += 1;
                let (_, batch) =
                    OpenTurn::open(TurnId::new(self.next_turn), WORKER, None, &pending)
                        .expect("domain cannot tell");
                self.refuse(&batch, what);
            }
        }
    }

    fn check(&self) {
        for (id, row) in &self.store.mails {
            let turns = self.offered_in.get(id).cloned().unwrap_or_default();
            match row.state {
                MailState::Acknowledged(turn) => {
                    assert!(
                        self.truly_completed.contains(&turn),
                        "{id:?} acked by {turn:?}"
                    );
                    assert_eq!(self.store.turns[&turn].1, TurnRow::Completed);
                    assert!(
                        turns.contains(&turn),
                        "{id:?} acked in a turn it was not offered in"
                    );
                }
                MailState::Offered(turn) => {
                    assert!(matches!(self.store.turns[&turn].1, TurnRow::Open(_)));
                }
                MailState::Recorded => {}
            }
            if row.recipient == HUMAN {
                for turn in &turns {
                    assert!(
                        self.session_turns.contains_key(turn),
                        "mail to the Human offered in {turn:?}, which no session's"
                    );
                }
            }
            let unfinished = turns
                .iter()
                .any(|t| matches!(self.store.turns[t].1, TurnRow::Unfinished(_)));
            assert_eq!(
                row.redelivered, unfinished,
                "{id:?} redelivered mark is wrong"
            );
        }
        for (turn, (_, row)) in &self.store.turns {
            if *row == TurnRow::Completed {
                assert!(
                    self.truly_completed.contains(turn),
                    "{turn:?} completed without an end"
                );
            }
        }
        assert_eq!(
            self.store.mails.len() as u64,
            self.next_mail,
            "a mail disappeared"
        );
        for (turn, (participant, row)) in &self.store.turns {
            if let (TurnRow::Open(_), Some(session)) = (row, self.store.turn_sessions.get(turn)) {
                assert_eq!(
                    self.store.attended.get(participant),
                    Some(session),
                    "{turn:?} is open for a session that does not attend"
                );
            }
        }
        assert_eq!(self.store.attended.get(&HUMAN).copied(), self.attending);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn the_lifecycle_invariants_hold(ops in prop::collection::vec(op(), 1..60)) {
        let mut world = World::default();
        for op in &ops {
            world.step(op);
            world.check();
        }
    }
}

/// The sequences above are not vacuous: across many runs every kind of step does its work.
#[test]
fn the_generated_sequences_reach_every_outcome() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;

    let mut runner = TestRunner::deterministic();
    let (mut acked, mut redelivered, mut stray) = (0, 0, 0);
    let (mut human_acked, mut session_left) = (0, 0);
    let mut refused: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..1000 {
        let ops = prop::collection::vec(op(), 1..60)
            .new_tree(&mut runner)
            .unwrap()
            .current();
        let mut world = World::default();
        for op in &ops {
            let before = world.store.clone();
            world.step(op);
            if matches!(op, Op::Report { .. }) && world.store == before && world.open.is_some() {
                stray += 1;
            }
        }
        let rows = world.store.mails.values();
        acked += rows
            .clone()
            .filter(|r| matches!(r.state, MailState::Acknowledged(_)))
            .count();
        human_acked += rows
            .clone()
            .filter(|r| r.recipient == HUMAN && matches!(r.state, MailState::Acknowledged(_)))
            .count();
        redelivered += rows.filter(|r| r.redelivered).count();
        session_left += world
            .store
            .turns
            .values()
            .filter(|(_, row)| {
                *row == TurnRow::Unfinished(descant_domain::turn::UnfinishedReason::Abandoned(
                    AbandonCause::SessionLeft,
                ))
            })
            .count();
        for (kind, n) in world.refused {
            *refused.entry(kind).or_default() += n;
        }
    }
    println!(
        "acked {acked} (the Human's {human_acked}), redelivered {redelivered}, stray {stray}, \
         turns ended by a session leaving {session_left}, refused {refused:?}"
    );
    assert!(acked > 100 && redelivered > 100 && stray > 50);
    assert!(human_acked > 50 && session_left > 50);
    assert_eq!(
        refused.len(),
        10,
        "some forgery was never tried: {refused:?}"
    );
    assert!(refused.values().all(|n| *n >= 20), "{refused:?}");
}
