//! SQLite applies the write rule exactly as the model store of `domain`'s tests does: random
//! sequences of batches, many built from wrongly restored values, are given to both; each must
//! accept or refuse for the same reason, and afterwards both must hold the same rows. Two
//! sessions take, leave and take over the Human's participant, with or without ending its turn
//! (FEAT-003), and turns are opened for them, for the wrong one, and restored with the wrong one.

#[path = "../../domain/tests/common/mod.rs"]
mod model;

use std::collections::BTreeMap;

use descant_domain::batch::{Batch, Refused, TurnRow};
use descant_domain::ids::{
    AgentTurnId, ClientId, MailId, ParticipantId, ParticipantKind, SessionId, TeamId, TurnId,
};
use descant_domain::mail::MailState;
use descant_domain::mail::{Body, Label, Mail};
use descant_domain::turn::{AbandonCause, OpenTurn, Outcome, ReportedEnd, Settlement};
use descant_store::{Delivery, DeliveryOutcome, NewMail, NewSession, Sent, Store, StoreError};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Op {
    Send {
        from: u64,
        to: u64,
        client: u8,
        body: u8,
    },
    Open {
        who: u64,
        reuse_turn: Option<usize>,
        drop_last: bool,
        forge: Option<(usize, Forge)>,
        /// The session the turn is opened for: none (a worker's), session 1 or 2, or (0) the
        /// one attending the Human's participant, if any.
        session: Option<u64>,
    },
    /// Session 1 or 2 attends the Human's participant (`take`) or leaves what it attends,
    /// ending the turn left behind when `end_turn`.
    Attend(Attend),
    Bind {
        turn: usize,
        unbound: bool,
    },
    End {
        turn: usize,
        agent: Agent,
        how: How,
        mails: Mails,
        other_worker: bool,
        other_session: bool,
    },
}

/// Session 1 or 2 attends the Human's participant (`take`) or leaves what it attends, ending
/// the turns left behind when `end_turn`.
#[derive(Debug, Clone, Copy)]
struct Attend {
    session: u64,
    take: bool,
    end_turn: bool,
    forged: Option<Ending>,
}

/// A forged ending given with a change of attendance, which must be refused.
#[derive(Debug, Clone, Copy)]
enum Ending {
    /// The turns left behind are given completed instead.
    Completed,
    /// An open turn this change does not leave behind (a worker's, or another session's) is also
    /// given, ended as if left behind.
    Unrelated,
}

#[derive(Debug, Clone, Copy)]
enum Forge {
    Recipient,
    Mark,
    Recorded,
}

#[derive(Debug, Clone, Copy)]
enum Agent {
    AsStored,
    Missing,
    Other,
}

#[derive(Debug, Clone, Copy)]
enum How {
    Report(Outcome),
    Abandon(AbandonCause),
}

#[derive(Debug, Clone, Copy)]
enum Mails {
    Offered,
    DropOne,
    AddAnother(usize),
}

fn op() -> impl Strategy<Value = Op> {
    let send = (1..=3u64, 1..=3u64, 0..4u8, 0..2u8).prop_map(|(from, to, client, body)| Op::Send {
        from,
        to,
        client,
        body,
    });
    let forge = prop_oneof![
        Just(Forge::Recipient),
        Just(Forge::Mark),
        Just(Forge::Recorded)
    ];
    let open = (
        prop_oneof![4 => Just(1u64), 1 => Just(2), 4 => Just(3)],
        prop::option::weighted(0.1, 0..8usize),
        prop::bool::weighted(0.15),
        prop::option::weighted(0.2, (0..8usize, forge)),
        prop::option::weighted(
            0.5,
            prop_oneof![1 => Just(1u64), 1 => Just(2), 2 => Just(0)],
        ),
    )
        .prop_map(|(who, reuse_turn, drop_last, forge, session)| Op::Open {
            who,
            reuse_turn,
            drop_last,
            forge,
            session,
        });
    let forged = prop::option::weighted(
        0.4,
        prop_oneof![3 => Just(Ending::Completed), 2 => Just(Ending::Unrelated)],
    );
    let attend = (
        1..=2u64,
        prop::bool::weighted(0.7),
        prop::bool::weighted(0.6),
        forged,
    )
        .prop_map(|(session, take, end_turn, forged)| {
            Op::Attend(Attend {
                session,
                take,
                end_turn,
                forged,
            })
        });
    let bind = (0..8usize, prop::bool::weighted(0.2))
        .prop_map(|(turn, unbound)| Op::Bind { turn, unbound });
    let outcome = prop_oneof![
        3 => Just(Outcome::Completed),
        1 => Just(Outcome::Interrupted),
        1 => Just(Outcome::Failed)
    ];
    let cause = prop_oneof![
        Just(AbandonCause::ProcessExited),
        Just(AbandonCause::DaemonRestarted),
        Just(AbandonCause::WriteFailed),
        Just(AbandonCause::StartFailed)
    ];
    let how = prop_oneof![3 => outcome.prop_map(How::Report), 1 => cause.prop_map(How::Abandon)];
    let agent =
        prop_oneof![6 => Just(Agent::AsStored), 1 => Just(Agent::Missing), 1 => Just(Agent::Other)];
    let mails = prop_oneof![
        6 => Just(Mails::Offered),
        1 => Just(Mails::DropOne),
        1 => (0..8usize).prop_map(Mails::AddAnother)
    ];
    let end = (
        0..8usize,
        agent,
        how,
        mails,
        prop::bool::weighted(0.1),
        prop::bool::weighted(0.1),
    )
        .prop_map(
            |(turn, agent, how, mails, other_worker, other_session)| Op::End {
                turn,
                agent,
                how,
                mails,
                other_worker,
                other_session,
            },
        );
    prop_oneof![4 => send, 3 => open, 1 => bind, 3 => end, 2 => attend]
}

struct Pair {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    sqlite: Store,
    model: model::Store,
    team: TeamId,
    /// `(sender, client id)` -> `(recipient, body, mail)`, to predict sends.
    sends: BTreeMap<(u64, u8), (u64, u8, MailId)>,
    /// Every offer of each mail and how it ended, worked out from the model's rows before and
    /// after each accepted batch, not from the batches.
    deliveries: BTreeMap<MailId, Vec<Delivery>>,
    /// How often each refusal was seen, for the coverage test.
    refused: BTreeMap<String, usize>,
}

impl Pair {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("descant.db");
        let mut sqlite = Store::open(&path).unwrap();
        let team = sqlite.create_team("t", "lead-peer", "", "/").unwrap();
        // The model's participants: 1 and 3 are workers, 2 is the Human.
        for (n, kind) in [
            (1, ParticipantKind::Worker),
            (2, ParticipantKind::Human),
            (3, ParticipantKind::Worker),
        ] {
            let id = sqlite.add_participant(team, "r", kind).unwrap();
            assert_eq!(id, ParticipantId::new(n));
        }
        for n in 1..=2u64 {
            let agent_session = format!("s{n}");
            let id = sqlite
                .register_session(&NewSession {
                    agent: "codex",
                    agent_session: Some(&agent_session),
                    process: None,
                    directory: "/",
                    codex_home: None,
                })
                .unwrap();
            assert_eq!(id, SessionId::new(n));
        }
        Self {
            _dir: dir,
            path,
            sqlite,
            model: model::Store::default(),
            team,
            sends: BTreeMap::new(),
            deliveries: BTreeMap::new(),
            refused: BTreeMap::new(),
        }
    }

    fn turn_ids(&self) -> Vec<TurnId> {
        self.model.turns.keys().copied().collect()
    }

    fn mail_ids(&self) -> Vec<MailId> {
        self.model.mails.keys().copied().collect()
    }

    /// Gives the batch to both stores; they must agree.
    fn both(&mut self, batch: &Batch) {
        let before = self.model.mails.clone();
        let model = self.model.apply(batch);
        if model.is_ok() {
            self.expect_deliveries(&before);
        }
        let sqlite = refusal(self.sqlite.apply(batch));
        assert_eq!(sqlite, model, "SQLite and the model disagree on {batch:?}");
        self.count(model);
    }

    /// Gives the change of attendance to both stores; they must agree.
    fn attend(&mut self, session: SessionId, take: bool, ending: &[Batch]) {
        let before = self.model.mails.clone();
        let target = take.then_some(HUMAN);
        let model = self.model.attend(session, target, ending);
        if model.is_ok() {
            self.expect_deliveries(&before);
        }
        let sqlite = refusal(self.sqlite.attend(session, target, ending).map(|_| ()));
        assert_eq!(
            sqlite, model,
            "SQLite and the model disagree on {session:?} attending {target:?} after {ending:?}"
        );
        self.count(model);
    }

    fn count(&mut self, outcome: Result<(), Refused>) {
        if let Err(why) = outcome {
            let kind = format!("{why:?}");
            let kind = kind.split('(').next().unwrap_or_default().to_owned();
            *self.refused.entry(kind).or_default() += 1;
        }
    }

    fn step(&mut self, op: &Op) {
        match op {
            Op::Send {
                from,
                to,
                client,
                body,
            } => self.send(*from, *to, *client, *body),
            Op::Open {
                who,
                reuse_turn,
                drop_last,
                forge,
                session,
            } => {
                // A turn for a session is mostly the Human's; for worker 3, a forgery.
                let who = match (session, *who) {
                    (Some(_), 1) => HUMAN,
                    _ => ParticipantId::new(*who),
                };
                let mut pending = self.model.pending_for(who);
                if *drop_last {
                    pending.pop();
                }
                if let Some((i, how)) = forge {
                    let ids = self.mail_ids();
                    if let Some(id) = ids.get(i % ids.len().max(1)) {
                        let row = self.model.mails[id];
                        let forged = match how {
                            Forge::Recipient => descant_domain::batch::MailRow {
                                recipient: who,
                                ..row
                            },
                            Forge::Mark => descant_domain::batch::MailRow {
                                redelivered: !row.redelivered,
                                ..row
                            },
                            Forge::Recorded => descant_domain::batch::MailRow {
                                state: descant_domain::mail::MailState::Recorded,
                                ..row
                            },
                        };
                        pending.retain(|m| m.id() != *id);
                        pending.push(Mail::restore(*id, forged));
                    }
                }
                let turns = self.turn_ids();
                let id = match reuse_turn {
                    Some(i) if !turns.is_empty() => turns[i % turns.len()],
                    _ => self.sqlite.next_turn_id().unwrap(),
                };
                let opened = match session {
                    None => OpenTurn::open(id, who, None, &pending),
                    Some(s) => {
                        let attending = self.model.attended.get(&HUMAN).copied();
                        let session = match *s {
                            0 => attending.unwrap_or(SessionId::new(1)),
                            n => SessionId::new(n),
                        };
                        OpenTurn::open_attended(id, who, session, None, &pending)
                    }
                };
                if let Ok((_, batch)) = opened {
                    self.both(&batch);
                }
            }
            Op::Attend(op) => self.attend_op(*op),
            Op::Bind { turn, unbound } => {
                let Some(mut open) = self.restore(*turn, *unbound) else {
                    return;
                };
                let agent = AgentTurnId::new(format!("agent-{}", open.id().get()));
                if let Ok(batch) = open.bind(agent) {
                    self.both(&batch);
                }
            }
            Op::End {
                turn,
                agent,
                how,
                mails,
                other_worker,
                other_session,
            } => {
                self.end(*turn, *agent, *how, *mails, *other_worker, *other_session);
            }
        }
    }

    /// `session` takes the Human's participant (`take`) or leaves; with `end_turn`, the turns
    /// this leaves behind end in the same change: the session's own, and, when it takes the
    /// participant, the open turn of the session it replaces.
    fn attend_op(&mut self, op: Attend) {
        let Attend {
            session,
            take,
            end_turn,
            forged,
        } = op;
        let complete = matches!(forged, Some(Ending::Completed));
        let unrelated = matches!(forged, Some(Ending::Unrelated));
        let session = SessionId::new(session);
        let mut ending = Vec::new();
        let leaves = |model: &model::Store, id: TurnId| {
            model
                .turn_sessions
                .get(&id)
                .is_some_and(|s| *s == session || (take && model.attended.get(&HUMAN) == Some(s)))
        };
        if unrelated {
            let other = self.model.turns.iter().find_map(|(id, (_, row))| {
                (matches!(row, TurnRow::Open(_)) && !leaves(&self.model, *id)).then_some(*id)
            });
            if let Some(id) = other {
                let open = self.model.open_turn(id);
                let offered = self.model.offered_in(id);
                ending.push(
                    open.abandon(AbandonCause::SessionLeft)
                        .return_batch(&offered)
                        .unwrap(),
                );
            }
        }
        if end_turn {
            for id in self.model.turn_sessions.keys().copied().collect::<Vec<_>>() {
                if leaves(&self.model, id) && matches!(self.model.turns[&id].1, TurnRow::Open(_)) {
                    let open = self.model.open_turn(id);
                    let offered = self.model.offered_in(id);
                    // With `complete`, the turn is given completed instead: a forgery.
                    let batch = if complete {
                        let own = open.agent_turn().cloned();
                        let Settlement::Completed(proof) = open.settle(&ReportedEnd {
                            agent_turn: own,
                            outcome: Outcome::Completed,
                            failure: None,
                        }) else {
                            unreachable!("its own id completes it")
                        };
                        proof.acknowledge(&offered).unwrap()
                    } else {
                        open.abandon(AbandonCause::SessionLeft)
                            .return_batch(&offered)
                            .unwrap()
                    };
                    ending.push(batch);
                }
            }
        }
        self.attend(session, take, &ending);
    }

    /// A turn as the model holds it, or, when it is not open or `unbound`, restored wrongly as
    /// open with no binding.
    fn restore(&self, i: usize, unbound: bool) -> Option<OpenTurn> {
        let turns = self.turn_ids();
        let id = *turns.get(i % turns.len().max(1))?;
        let (participant, row) = &self.model.turns[&id];
        let agent = match row {
            TurnRow::Open(agent) if !unbound => agent.clone(),
            TurnRow::Open(_) | TurnRow::Completed | TurnRow::Unfinished(_) => None,
        };
        let session = self.model.turn_sessions.get(&id).copied();
        Some(OpenTurn::restore_for(id, *participant, session, agent))
    }

    fn send(&mut self, from: u64, to: u64, client: u8, body: u8) {
        let new = NewMail {
            team: self.team,
            sender: ParticipantId::new(from),
            recipient: ParticipantId::new(to),
            client_id: ClientId::new(format!("c{client}")),
            body: Body::new(format!("body {body}")),
            label: Label::default(),
        };
        let got = self.sqlite.send(&new);
        match self.sends.get(&(from, client)) {
            Some(&(r, b, id)) if (r, b) == (to, body) => {
                assert_eq!(got.unwrap(), Sent::Repeated(id));
            }
            Some(&(_, _, id)) => {
                assert!(matches!(got, Err(StoreError::ClientIdReused(first)) if first == id));
            }
            None => {
                let Ok(Sent::Recorded(id)) = got else {
                    panic!("send failed: {got:?}")
                };
                self.model.record(id, new.recipient);
                self.sends.insert((from, client), (to, body, id));
            }
        }
    }

    fn end(
        &mut self,
        turn: usize,
        agent: Agent,
        how: How,
        mails: Mails,
        other_worker: bool,
        other_session: bool,
    ) {
        let Some(mut open) = self.restore(turn, false) else {
            return;
        };
        if other_worker {
            // The turn restored under the other worker.
            let other = ParticipantId::new(4 - open.participant().get());
            open =
                OpenTurn::restore_for(open.id(), other, open.session(), open.agent_turn().cloned());
        }
        if other_session {
            // The turn restored with the other session, or with one when it had none.
            let other = match open.session() {
                Some(s) => SessionId::new(3 - s.get()),
                None => SessionId::new(1),
            };
            open = OpenTurn::restore_for(
                open.id(),
                open.participant(),
                Some(other),
                open.agent_turn().cloned(),
            );
        }
        let id = open.id();
        let mut offered = self.model.offered_in(id);
        match mails {
            Mails::Offered => {}
            Mails::DropOne => {
                offered.pop();
            }
            Mails::AddAnother(i) => {
                let ids = self.mail_ids();
                if let Some(other) = ids.get(i % ids.len().max(1)) {
                    offered.push(self.model.mail(*other));
                }
            }
        }
        let agent_turn = match agent {
            Agent::AsStored => open.agent_turn().cloned(),
            Agent::Missing => None,
            Agent::Other => Some(AgentTurnId::new("someone-else")),
        };
        let settlement = match how {
            How::Report(outcome) => open.settle(&ReportedEnd {
                agent_turn,
                outcome,
                failure: None,
            }),
            How::Abandon(cause) => Settlement::Unfinished(open.abandon(cause)),
        };
        let batch = match settlement {
            Settlement::Completed(proof) => proof.acknowledge(&offered),
            Settlement::Unfinished(ended) => ended.return_batch(&offered),
            Settlement::Stray(_) => return,
        };
        if let Ok(batch) = batch {
            self.both(&batch);
        }
    }

    fn expect_deliveries(&mut self, before: &BTreeMap<MailId, descant_domain::batch::MailRow>) {
        for (id, after) in &self.model.mails {
            let was = before.get(id).map(|row| row.state);
            if was == Some(after.state) {
                continue;
            }
            let list = self.deliveries.entry(*id).or_default();
            if let Some(MailState::Offered(turn)) = was {
                let open = list.last_mut().expect("an offer was recorded");
                assert_eq!(open.turn, turn);
                open.outcome = Some(match after.state {
                    MailState::Acknowledged(_) => DeliveryOutcome::Acknowledged,
                    MailState::Recorded | MailState::Offered(_) => DeliveryOutcome::Returned,
                });
            }
            if let MailState::Offered(turn) = after.state {
                list.push(Delivery {
                    turn,
                    outcome: None,
                });
            }
        }
    }

    /// Both stores hold the same rows.
    fn same(&self, sqlite: &Store) {
        for (id, row) in &self.model.mails {
            assert_eq!(
                sqlite.mail(*id).unwrap().map(|m| m.row()),
                Some(*row),
                "{id:?}"
            );
            let expected = self.deliveries.get(id).cloned().unwrap_or_default();
            assert_eq!(
                sqlite.deliveries(*id).unwrap(),
                expected,
                "deliveries of {id:?}"
            );
        }
        let next_mail = MailId::new(self.model.mails.len() as u64 + 1);
        assert_eq!(
            sqlite.mail(next_mail).unwrap(),
            None,
            "SQLite has a mail the model lacks"
        );
        for (id, row) in &self.model.turns {
            assert_eq!(sqlite.turn(*id).unwrap().as_ref(), Some(row), "{id:?}");
            assert_eq!(
                sqlite.turn_session(*id).unwrap(),
                self.model.turn_sessions.get(id).copied(),
                "the session of {id:?}"
            );
        }
        for p in 1..=3 {
            let p = ParticipantId::new(p);
            assert_eq!(
                sqlite.attended_by(p).unwrap(),
                self.model.attended.get(&p).copied(),
                "the session attending {p:?}"
            );
        }
        let next_turn = self.model.turns.keys().last().map_or(1, |t| t.get() + 1);
        assert_eq!(sqlite.next_turn_id().unwrap(), TurnId::new(next_turn));
    }
}

const HUMAN: ParticipantId = ParticipantId::new(2);

/// A store call's result as the model gives it: the write rule's refusal, or nothing.
fn refusal(result: Result<(), StoreError>) -> Result<(), Refused> {
    match result {
        Ok(()) => Ok(()),
        Err(StoreError::Refused(why)) => Err(why),
        Err(other) => panic!("SQLite failed: {other}"),
    }
}

fn run(ops: &[Op]) -> Pair {
    let mut pair = Pair::new();
    for op in ops {
        pair.step(op);
        pair.same(&pair.sqlite);
    }
    let reopened = Store::open(&pair.path).unwrap();
    pair.same(&reopened);
    pair
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn sqlite_applies_the_write_rule_as_the_model_does(ops in prop::collection::vec(op(), 1..50)) {
        run(&ops);
    }
}

/// Every refusal of the rule is reached, so the agreement above is not only on accepted batches.
#[test]
fn the_sequences_reach_every_refusal() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;

    let mut runner = TestRunner::deterministic();
    let mut refused: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..300 {
        let ops = prop::collection::vec(op(), 1..50)
            .new_tree(&mut runner)
            .unwrap()
            .current();
        for (kind, n) in run(&ops).refused {
            *refused.entry(kind).or_default() += n;
        }
    }
    println!("refused: {refused:?}");
    let every = [
        Refused::TurnRow(TurnId::new(0)),
        Refused::MailRow(MailId::new(0)),
        Refused::NotAWorker(ParticipantId::new(0)),
        Refused::PendingLeftBehind(MailId::new(0)),
        Refused::SecondOpenTurn(ParticipantId::new(0)),
        Refused::MailLeftOffered(MailId::new(0)),
        Refused::NotAttended(ParticipantId::new(0)),
        Refused::OpenTurnLeft(TurnId::new(0)),
        Refused::NotLeftBehind(None),
    ];
    for why in every {
        let kind = format!("{why:?}");
        let kind = kind.split('(').next().unwrap_or_default();
        assert!(
            refused.get(kind).copied().unwrap_or(0) >= 10,
            "{kind} too rare: {refused:?}"
        );
    }
}
