//! Properties of the assignment lifecycle over generated sequences of acts (FEAT-004 WP-003): no
//! accepted writable assignment without a candidate; no two holding leases with overlapping
//! scopes; one holding lease per holder, within `max_writers`; a superseded holder's handback
//! refused; a holding lease only for a dispatched or handed-back assignment.

use std::collections::BTreeMap;

use descant_domain::assignment::{
    self, AcceptFacts, Actor, Assignment, CommitId, Decision, Handback, Holder, Lease, LeaseChange,
    LeaseState, Reason, Scope, State, Team, Transition, Work, WorkRefusal,
};
use descant_domain::authorize::Member;
use descant_domain::ids::{AssignmentId, LeaseId, ParticipantId, ParticipantKind, RunId};
use descant_domain::mail::Body;
use descant_domain::score::{Isolation, Limits, Right, Role, RoleName, Score};
use proptest::prelude::*;

const MAX_WRITERS: u32 = 2;
const LEAD: u64 = 1;
const WRITERS: [u64; 3] = [2, 3, 4];
const SCOPES: [&str; 4] = ["src", "src/a", "docs", "."];

fn name(text: &str) -> RoleName {
    RoleName::new(text).unwrap()
}

fn score() -> Score {
    let lead = Role {
        may_message: [name("peer")].into(),
        may_start: [name("peer")].into(),
        work: [
            Right::Create,
            Right::Dispatch,
            Right::Answer,
            Right::Decide,
            Right::Verify,
        ]
        .into(),
        ..Role::default()
    };
    let peer = Role {
        may_message: [name("lead")].into(),
        max_instances: 3,
        work: [Right::Write].into(),
        isolation: Isolation::Worktree,
        ..Role::default()
    };
    let roles = BTreeMap::from([(name("lead"), lead), (name("peer"), peer)]);
    let limits = Limits {
        max_participants: 8,
        max_writers: Some(MAX_WRITERS),
    };
    Score::new(name("lead"), limits, roles).unwrap()
}

fn members() -> Vec<Member> {
    let mut all = vec![Member {
        id: ParticipantId::new(LEAD),
        role: name("lead"),
        kind: ParticipantKind::Human,
        started_by: None,
        held: false,
        retries: 0,
    }];
    for id in WRITERS {
        all.push(Member {
            id: ParticipantId::new(id),
            role: name("peer"),
            kind: ParticipantKind::Worker,
            started_by: Some(ParticipantId::new(LEAD)),
            held: false,
            retries: 0,
        });
    }
    all
}

fn commit(n: u32) -> CommitId {
    CommitId::new(&format!("{n:040x}")).unwrap()
}

/// One generated act: which, on which assignment, by which writer, and a choice among its
/// variants.
#[derive(Debug, Clone)]
struct Step {
    act: u8,
    assignment: usize,
    writer: usize,
    choice: u8,
}

fn step() -> impl Strategy<Value = Step> {
    (0u8..9, 0usize..4, 0usize..3, 0u8..4).prop_map(|(act, assignment, writer, choice)| Step {
        act,
        assignment,
        writer,
        choice,
    })
}

/// The store, as the shell would keep it.
struct World {
    score: Score,
    members: Vec<Member>,
    assignments: Vec<Assignment>,
    leases: Vec<Lease>,
    stopped: [bool; 3],
    commits: u32,
}

impl World {
    fn new() -> Self {
        Self {
            score: score(),
            members: members(),
            assignments: Vec::new(),
            leases: Vec::new(),
            stopped: [false; 3],
            commits: 1,
        }
    }

    fn holding_lease(&self, a: AssignmentId) -> Option<usize> {
        self.leases
            .iter()
            .position(|l| l.assignment == a && l.state.holds())
    }

    /// The caller's latest lease on an assignment.
    fn latest_lease(&self, a: AssignmentId, holder: ParticipantId) -> Option<Lease> {
        self.leases
            .iter()
            .rev()
            .find(|l| l.assignment == a && l.holder == holder)
            .cloned()
    }

    fn apply(&mut self, index: usize, t: &Transition) {
        let a = &mut self.assignments[index];
        a.state = t.next;
        if let assignment::Event::Dispatched { to, .. } = t.event {
            a.assignee = Some(to);
            a.dispatcher = Some(ParticipantId::new(LEAD));
        }
        if let assignment::Event::HandedBack {
            candidate: Some(n),
            handback: Handback::Candidate { commit, .. },
        } = &t.event
        {
            a.latest = Some((*n, commit.clone()));
        }
        let id = a.id;
        if let Some(l) = self.holding_lease(id) {
            match t.lease {
                LeaseChange::Keep => {}
                LeaseChange::Release => self.leases[l].state = LeaseState::Released,
                LeaseChange::Supersede => self.leases[l].state = LeaseState::Superseded,
            }
        }
    }

    fn run(&mut self, s: &Step) {
        let lead = Actor::from(&self.members[0]);
        let writer = Actor::from(&self.members[1 + s.writer]);
        if s.act == 0 || self.assignments.is_empty() {
            let team = Team {
                score: &self.score,
                members: &self.members,
            };
            if assignment::create(team, &lead).is_ok() {
                let work = if s.choice == 3 {
                    Work::ReadOnly
                } else {
                    Work::Writable(Scope::new([SCOPES[usize::from(s.choice)]]).unwrap())
                };
                let id = AssignmentId::new(self.assignments.len() as u64 + 1);
                self.assignments.push(Assignment {
                    id,
                    creator: lead.id,
                    work,
                    base: commit(0),
                    state: State::Created,
                    assignee: None,
                    dispatcher: None,
                    latest: None,
                });
            }
            return;
        }
        let index = s.assignment % self.assignments.len();
        let a = self.assignments[index].clone();
        let (score, members) = (self.score.clone(), self.members.clone());
        let team = Team {
            score: &score,
            members: &members,
        };
        let why = Reason::new("r").unwrap();
        let result = match s.act {
            1 => {
                let to = &members[1 + s.writer];
                let t = assignment::dispatch(team, &lead, &a, to);
                if t.is_ok() && !self.take_lease_for(&a, to.id) {
                    return;
                }
                t
            }
            2 => {
                let lease = self.latest_lease(a.id, writer.id);
                let handback = self.next_handback(&a);
                let t = assignment::hand_back(team, &writer, &a, lease.as_ref(), handback);
                check_handback(&a, lease.as_ref(), &t);
                t
            }
            3 => {
                let decision = match s.choice {
                    0 | 1 => Decision::Accept {
                        candidate: a.latest.as_ref().map(|(n, _)| *n),
                        override_reason: None,
                    },
                    2 => Decision::SendBack(why),
                    _ => Decision::Abandon(why),
                };
                assignment::decide(team, &lead, &a, decision, &AcceptFacts::default())
            }
            4 => assignment::abandon(team, &lead, &a, why),
            5 => {
                let holder = a.assignee.map_or(Holder::RunningWorker, |p| {
                    let n = WRITERS.iter().position(|w| *w == p.get());
                    match n {
                        Some(n) if self.stopped[n] => Holder::StoppedWorker,
                        Some(_) => Holder::RunningWorker,
                        None => Holder::Human,
                    }
                });
                let lease = self.holding_lease(a.id).map(|l| self.leases[l].id);
                assignment::reclaim(team, &lead, &a, holder, lease)
            }
            6 => {
                self.stopped[s.writer] = !self.stopped[s.writer];
                return;
            }
            7 => assignment::verify(team, &lead, &a, RunId::new(1)),
            _ => assignment::ask(team, &writer, &a, Body::new("?")),
        };
        if let Ok(t) = result {
            self.apply(index, &t);
        }
    }

    /// Takes a lease for a writable dispatch; false when `take_lease` refuses it.
    fn take_lease_for(&mut self, a: &Assignment, to: ParticipantId) -> bool {
        let Work::Writable(scope) = &a.work else {
            return true;
        };
        match assignment::take_lease(&self.leases, to, scope, Isolation::Worktree, MAX_WRITERS) {
            Ok(()) => {
                self.leases.push(Lease {
                    id: LeaseId::new(self.leases.len() as u64 + 1),
                    assignment: a.id,
                    holder: to,
                    scope: scope.clone(),
                    level: Isolation::Worktree,
                    state: LeaseState::Live,
                });
                true
            }
            Err(refusal) => {
                assert!(matches!(
                    refusal.code(),
                    "writer_busy" | "scope_conflict" | "writer_limit"
                ));
                false
            }
        }
    }

    /// A handback of the assignment's kind, with a new commit for a writable one.
    fn next_handback(&mut self, a: &Assignment) -> Handback {
        match a.work {
            Work::ReadOnly => Handback::Text(Body::new("done")),
            Work::Writable(_) => {
                self.commits += 1;
                Handback::Candidate {
                    commit: commit(self.commits),
                    paths: Vec::new(),
                }
            }
        }
    }

    fn check(&self) {
        for a in &self.assignments {
            if a.state == State::Accepted && matches!(a.work, Work::Writable(_)) {
                assert!(a.latest.is_some(), "accepted without a candidate: {a:?}");
            }
            if let Some(l) = self.holding_lease(a.id) {
                assert!(
                    matches!(a.state, State::Dispatched | State::HandedBack),
                    "a holding lease on a {} assignment",
                    a.state
                );
                assert_eq!(Some(self.leases[l].holder), a.assignee);
            }
        }
        let holding: Vec<&Lease> = self.leases.iter().filter(|l| l.state.holds()).collect();
        assert!(holding.len() <= MAX_WRITERS as usize);
        for (n, one) in holding.iter().enumerate() {
            for other in &holding[n + 1..] {
                assert_ne!(one.holder, other.holder, "two leases of one holder");
                assert!(
                    one.scope.overlap(&other.scope).is_none(),
                    "overlapping leases: {one:?} {other:?}"
                );
            }
        }
    }
}

/// A writable handback is allowed only with a live lease, and a superseded one is refused naming
/// it.
fn check_handback(a: &Assignment, lease: Option<&Lease>, t: &Result<Transition, WorkRefusal>) {
    if t.is_ok() && matches!(a.work, Work::Writable(_)) {
        let live = lease.is_some_and(|l| l.state == LeaseState::Live);
        assert!(live, "a writable handback without a live lease");
    }
    if let Some(l) = lease
        && l.state == LeaseState::Superseded
    {
        assert_eq!(t, &Err(WorkRefusal::LeaseSuperseded(l.id)));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn the_work_lifecycle_invariants_hold(steps in prop::collection::vec(step(), 1..60)) {
        let mut world = World::new();
        for s in &steps {
            world.run(s);
            world.check();
        }
    }
}

#[test]
fn the_generated_sequences_reach_acceptance_reclaim_and_refused_superseded_handbacks() {
    // A fixed walk through the paths the properties rely on reaching.
    let mut world = World::new();
    let walk = [
        (0, 0, 0, 0), // create a writable one on `src`
        (1, 0, 0, 0), // dispatch it to writer 0
        (2, 0, 0, 0), // hand it back
        (3, 0, 0, 0), // accept
        (0, 0, 0, 2), // create one on `docs`
        (1, 1, 1, 0), // dispatch it to writer 1
        (6, 0, 1, 0), // writer 1 stops
        (5, 1, 0, 0), // reclaim
        (2, 1, 1, 0), // writer 1 hands back: lease superseded
    ];
    for (act, assignment, writer, choice) in walk {
        world.run(&Step {
            act,
            assignment,
            writer,
            choice,
        });
        world.check();
    }
    assert_eq!(world.assignments[0].state, State::Accepted);
    assert_eq!(world.assignments[1].state, State::Created);
    assert_eq!(world.leases[1].state, LeaseState::Superseded);
}
