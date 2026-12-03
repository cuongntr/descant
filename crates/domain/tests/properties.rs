//! Property tests on the mail lifecycle (FEAT-002 design, "Verification").
//!
//! Random sequences of operations, including ends that name the wrong turn, proofs replayed
//! from earlier turns and mails restored with a forged state, are driven through `domain`'s
//! public API. A model store applies each transition through its accessors only, with
//! compare-and-set, as the real store must. After every step:
//!
//! 1. every acknowledged mail was offered in a turn whose agent reported it completed with the
//!    turn's own identity, and was acknowledged in that very turn;
//! 2. no mail disappears, and mail to a participant with no turns (the Human) stays recorded;
//! 3. a mail is marked redelivered exactly when a turn it was offered in ended unfinished;
//! 4. an offered mail is offered in the one open turn;
//! 5. when a turn opens, every recorded mail to the worker is offered and nothing else is;
//! 6. a transition built from a mail restored with a state its row does not hold is refused.

use std::collections::{BTreeMap, BTreeSet};

use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, TurnId};
use descant_domain::mail::{Mail, MailState, Transition};
use descant_domain::turn::{
    AbandonCause, CompletedTurn, OpenTurn, Outcome, ReportedEnd, Settlement,
};
use proptest::prelude::*;

const WORKER: ParticipantId = ParticipantId::new(1);
const HUMAN: ParticipantId = ParticipantId::new(2);

#[derive(Debug, Clone)]
enum Op {
    Record { to_worker: bool },
    OpenAndOffer,
    Bind,
    Report { outcome: Outcome, id: IdChoice },
    Abandon(AbandonCause),
    ReplayProof(usize),
    ForgeOffered(usize),
}

#[derive(Debug, Clone, Copy)]
enum IdChoice {
    Own,
    Other,
    Missing,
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
    prop_oneof![
        3 => any::<bool>().prop_map(|to_worker| Op::Record { to_worker }),
        3 => Just(Op::OpenAndOffer),
        1 => Just(Op::Bind),
        4 => (outcome, id).prop_map(|(outcome, id)| Op::Report { outcome, id }),
        1 => cause.prop_map(Op::Abandon),
        1 => (0usize..8).prop_map(Op::ReplayProof),
        1 => (0usize..8).prop_map(Op::ForgeOffered),
    ]
}

/// The model store: mail rows written only from transitions, plus what the test knows happened.
#[derive(Default)]
struct World {
    rows: BTreeMap<MailId, (ParticipantId, MailState, bool)>,
    open: Option<OpenTurn>,
    next_mail: u64,
    next_turn: u64,
    offered_in: BTreeMap<TurnId, BTreeSet<MailId>>,
    completed: BTreeSet<TurnId>,
    unfinished: BTreeSet<TurnId>,
    proofs: Vec<CompletedTurn>,
}

impl World {
    /// Compare-and-set: refused unless the row holds the transition's previous state.
    fn try_write(&mut self, t: &Transition) -> Result<(), ()> {
        let current = self.rows.get(&t.mail_id()).map(|(_, state, _)| *state);
        if current != t.previous_state() {
            return Err(());
        }
        let row = (t.recipient(), t.new_state(), t.redelivered());
        self.rows.insert(t.mail_id(), row);
        Ok(())
    }

    fn write(&mut self, t: &Transition) {
        self.try_write(t)
            .expect("a transition from the current row applies");
    }

    fn mail(&self, id: MailId) -> Mail {
        let (to, state, redelivered) = self.rows[&id];
        Mail::restore(id, to, state, redelivered)
    }

    fn ids(&self) -> Vec<MailId> {
        self.rows.keys().copied().collect()
    }

    fn offered_now(&self, turn: TurnId) -> Vec<MailId> {
        self.rows
            .iter()
            .filter(|(_, (_, state, _))| *state == MailState::Offered(turn))
            .map(|(id, _)| *id)
            .collect()
    }

    fn step(&mut self, op: &Op) {
        match op {
            Op::Record { to_worker } => self.record(*to_worker),
            Op::OpenAndOffer => self.open_and_offer(),
            Op::Bind => {
                if let Some(turn) = self.open.as_mut() {
                    let agent = AgentTurnId::new(format!("agent-{}", turn.id().get()));
                    let _ = turn.bind(agent);
                }
            }
            Op::Report { outcome, id } => self.report(*outcome, *id),
            Op::Abandon(cause) => {
                let Some(turn) = self.open.take() else { return };
                let turn_id = turn.id();
                let (ended, _) = turn.abandon(*cause);
                for id in self.offered_now(turn_id) {
                    let t = self.mail(id).return_to_pending(&ended).expect("return");
                    self.write(&t);
                }
                self.unfinished.insert(turn_id);
            }
            Op::ReplayProof(i) => {
                let Some(proof) = self.proofs.get(*i) else {
                    return;
                };
                for id in self.ids() {
                    let result = self.mail(id).acknowledge(proof);
                    assert!(result.is_err(), "an old proof acknowledged mail {id:?}");
                }
            }
            Op::ForgeOffered(i) => self.forge_offered(*i),
        }
    }

    fn record(&mut self, to_worker: bool) {
        self.next_mail += 1;
        let to = if to_worker { WORKER } else { HUMAN };
        let (_, t) = Mail::record(MailId::new(self.next_mail), to);
        self.write(&t);
    }

    fn open_and_offer(&mut self) {
        self.next_turn += 1;
        let opened = OpenTurn::open(TurnId::new(self.next_turn), WORKER, self.open.as_ref());
        let Ok((turn, _)) = opened else {
            assert!(self.open.is_some(), "open refused with no open turn");
            return;
        };
        for id in self.ids() {
            let mail = self.mail(id);
            let eligible = mail.state() == MailState::Recorded && mail.recipient() == WORKER;
            match mail.offer(&turn) {
                Ok(t) => {
                    assert!(eligible, "{id:?} offered although not eligible");
                    self.offered_in.entry(turn.id()).or_default().insert(id);
                    self.write(&t);
                }
                Err(_) => assert!(!eligible, "{id:?} refused although eligible"),
            }
        }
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
        match turn.settle(&ReportedEnd {
            agent_turn,
            outcome,
        }) {
            Settlement::Completed(proof, _) => {
                assert!(applies && outcome == Outcome::Completed);
                for id in self.offered_now(turn_id) {
                    let t = self.mail(id).acknowledge(&proof).expect("ack offered mail");
                    self.write(&t);
                }
                self.completed.insert(turn_id);
                self.proofs.push(proof);
            }
            Settlement::Unfinished(ended, _) => {
                assert!(applies && outcome != Outcome::Completed);
                for id in self.offered_now(turn_id) {
                    let t = self.mail(id).return_to_pending(&ended).expect("return");
                    self.write(&t);
                }
                self.unfinished.insert(turn_id);
            }
            Settlement::Stray(turn) => {
                assert!(!applies, "a matching end was called stray");
                self.open = Some(turn);
            }
        }
    }

    /// A mail restored as offered in a completed turn while its row says recorded: `domain`
    /// cannot tell, so the store's compare-and-set must refuse what it produces.
    fn forge_offered(&mut self, i: usize) {
        let Some(turn) = self.proofs.get(i).map(CompletedTurn::id) else {
            return;
        };
        let recorded: Vec<MailId> = self
            .rows
            .iter()
            .filter(|(_, (to, state, _))| *to == WORKER && *state == MailState::Recorded)
            .map(|(id, _)| *id)
            .collect();
        for id in recorded {
            let forged = Mail::restore(id, WORKER, MailState::Offered(turn), false);
            let t = forged
                .acknowledge(&self.proofs[i])
                .expect("domain accepts the forged value");
            assert!(
                self.try_write(&t).is_err(),
                "the store applied a forged {id:?}"
            );
        }
    }

    fn check(&self) {
        let open = self.open.as_ref().map(OpenTurn::id);
        for (id, (to, state, redelivered)) in &self.rows {
            match state {
                MailState::Acknowledged(turn) => {
                    assert!(
                        self.completed.contains(turn),
                        "{id:?} acked by an incomplete turn"
                    );
                    assert!(
                        self.offered_in[turn].contains(id),
                        "{id:?} acked in another turn"
                    );
                }
                MailState::Offered(turn) => assert_eq!(Some(*turn), open, "{id:?} offered stale"),
                MailState::Recorded => {}
            }
            if *to == HUMAN {
                assert_eq!(*state, MailState::Recorded, "mail to the Human moved");
            }
            let in_unfinished = self
                .offered_in
                .iter()
                .any(|(turn, ids)| ids.contains(id) && self.unfinished.contains(turn));
            assert_eq!(
                *redelivered, in_unfinished,
                "{id:?} redelivered mark is wrong"
            );
        }
        assert_eq!(self.rows.len() as u64, self.next_mail, "a mail disappeared");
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
