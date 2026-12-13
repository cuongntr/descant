//! Migration 6's tables written and read through the store (FEAT-004 WP-005): transitions
//! decided by `domain`, written under the write rule for work with their notices; the unique
//! indexes; a crash at each write of a transition (AC-003 for the store); and the reads of
//! status and the waiting view within 100 ms over a long history (the store's part of AC-018).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use descant_domain::assignment::{
    self, AcceptFacts, Actor, ChangedPath, CommitId, Decision, Handback, Holder, LeaseState,
    Outcome, Reason, Scope, State, Team, Transition, Work,
};
use descant_domain::authorize::Member;
use descant_domain::ids::{AssignmentId, LeaseId, ParticipantId, ParticipantKind, TeamId};
use descant_domain::mail::Body;
use descant_domain::score::{Isolation, Limits, Right, Role, RoleName, Score};
use descant_store::{NewAssignment, NewTeam, RunEnd, Store, StoreError, Write};
use rusqlite::Connection;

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
        max_instances: 4,
        work: [Right::Write].into(),
        isolation: Isolation::Worktree,
        ..Role::default()
    };
    let limits = Limits {
        max_participants: 8,
        max_writers: None,
    };
    Score::new(
        name("lead"),
        limits,
        BTreeMap::from([(name("lead"), lead), (name("peer"), peer)]),
    )
    .unwrap()
}

/// A file with a team in a repository: the Human as lead, and two peers.
struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    store: Store,
    score: Score,
    team: TeamId,
    members: Vec<Member>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("descant.db");
        Self::open(dir, path, true)
    }

    fn open(dir: tempfile::TempDir, path: PathBuf, found: bool) -> Self {
        let mut store = Store::open(&path).unwrap();
        let team = if found {
            let (team, _) = store
                .found_team_in(&NewTeam {
                    name: "t",
                    score: "slp",
                    score_text: "",
                    prompts: None,
                    founder: "lead",
                    directory: "/r",
                    repository: Some(("/r", "/r/.git")),
                })
                .unwrap();
            for _ in 0..2 {
                store
                    .add_participant(team, "peer", ParticipantKind::Worker)
                    .unwrap();
            }
            team
        } else {
            store.teams().unwrap()[0].id
        };
        let view = store.team_view(team).unwrap();
        let members = view
            .participants
            .iter()
            .map(|p| Member {
                id: p.id,
                role: p.role.clone(),
                kind: p.kind,
                started_by: None,
                held: false,
                retries: 0,
            })
            .collect();
        Self {
            _dir: dir,
            path,
            store,
            score: score(),
            team,
            members,
        }
    }

    fn lead(&self) -> Actor {
        Actor::from(&self.members[0])
    }

    fn peer(&self, n: usize) -> &Member {
        &self.members[1 + n]
    }

    fn team(&self) -> Team<'_> {
        Team {
            score: &self.score,
            members: &self.members,
        }
    }

    fn create(&mut self, scope: &str) -> AssignmentId {
        let lead = self.lead();
        assignment::create(self.team(), &lead).unwrap();
        let work = Work::Writable(Scope::new([scope]).unwrap());
        let (id, _) = self
            .store
            .create_assignment(&NewAssignment {
                team: self.team,
                creator: lead.id,
                outcome: &Body::new("fix the parser"),
                base: &commit(0),
                work: &work,
            })
            .unwrap();
        id
    }

    fn write(
        &mut self,
        a: AssignmentId,
        actor: ParticipantId,
        t: &Transition,
        lease: Option<LeaseId>,
        reference: Option<&str>,
    ) -> Result<descant_domain::ids::EventId, StoreError> {
        let read = self.store.assignment(self.team, a).unwrap().unwrap().state;
        self.store.write_transition(&Write {
            team: self.team,
            assignment: a,
            actor: Some(actor),
            sender: None,
            read,
            transition: t,
            lease,
            reference,
            run_end: None,
        })
    }

    /// Creates and dispatches a writable assignment to peer `n`, with a live lease.
    fn dispatched(&mut self, scope: &str, n: usize) -> (AssignmentId, LeaseId) {
        let a = self.create(scope);
        let to = self.peer(n).clone();
        let lease = self
            .store
            .take_lease(self.team, a, to.id, Isolation::Worktree, 3)
            .unwrap();
        let read = self.store.assignment(self.team, a).unwrap().unwrap();
        let t = assignment::dispatch(self.team(), &self.lead(), &read, &to).unwrap();
        let lead = self.lead().id;
        self.write(a, lead, &t, Some(lease), None).unwrap();
        (a, lease)
    }

    fn hand_back(&mut self, a: AssignmentId, n: usize, c: u8) -> Transition {
        let me = Actor::from(self.peer(n));
        let read = self.store.assignment(self.team, a).unwrap().unwrap();
        let lease = self.store.latest_lease(a, me.id).unwrap();
        let paths = vec![ChangedPath {
            path: "src/x.rs".into(),
            outside: false,
            contested: false,
        }];
        let handback = Handback::Candidate {
            commit: commit(c),
            paths,
        };
        assignment::hand_back(self.team(), &me, &read, lease.as_ref(), handback).unwrap()
    }

    fn sql(&self) -> Connection {
        Connection::open(&self.path).unwrap()
    }

    fn count(&self, query: &str) -> i64 {
        self.sql().query_row(query, [], |row| row.get(0)).unwrap()
    }
}

fn commit(n: u8) -> CommitId {
    CommitId::new(&format!("{n:02x}").repeat(20)).unwrap()
}

/// Verifies an assignment's first candidate: queued, running, passed; the result's notice goes
/// to the requester itself.
fn verify_passed(f: &mut Fixture, a: AssignmentId, read: &descant_domain::assignment::Assignment) {
    let lead = f.lead().id;
    let run = f.store.next_run_id().unwrap();
    let t = assignment::verify(f.team(), &f.lead(), read, run).unwrap();
    f.write(a, lead, &t, None, None).unwrap();
    assert_eq!(f.store.pending_runs(f.team).unwrap().len(), 1);
    assert!(f.store.work_waiting(f.team).unwrap().0[0].verifying);
    f.store.start_run(run, "/state/verification/1.log").unwrap();
    assert_eq!(f.store.running_runs().unwrap()[0].id, run);
    let t = assignment::verified(read, lead, run, commit(1), Outcome::Passed);
    f.store
        .write_transition(&Write {
            team: f.team,
            assignment: a,
            actor: None,
            sender: Some(lead),
            read: State::HandedBack,
            transition: &t,
            lease: None,
            reference: None,
            run_end: Some(RunEnd {
                exit_code: Some(0),
                keep_ignored: Some(false),
                log: Some("/s/verification/1.log"),
                detail: None,
            }),
        })
        .unwrap();
    assert!(f.store.passed(a, &commit(1)).unwrap());
    assert!(!f.store.passed(a, &commit(2)).unwrap());
}

/// The lifecycle's notices, in order, carry their kinds (CHG-001): the answer replies to the ask
/// notice its answerer got, the decision to the handback notice its decider got.
fn assert_notice_labels(f: &Fixture) {
    let labels: Vec<(i64, Option<String>, Option<i64>)> = f
        .sql()
        .prepare("SELECT id, kind, reply_to FROM mail WHERE event IS NOT NULL ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let id = |n: usize| labels[n].0;
    let got: Vec<(Option<&str>, Option<i64>)> = labels
        .iter()
        .map(|(_, kind, reply)| (kind.as_deref(), *reply))
        .collect();
    assert_eq!(
        got,
        [
            (Some("task"), None),
            (Some("ask"), None),
            (Some("note"), Some(id(1))),
            (Some("handback"), None),
            (Some("note"), None),
            (Some("note"), Some(id(3)))
        ]
    );
}

#[test]
fn a_whole_writable_lifecycle_is_written_with_its_events_leases_candidates_runs_and_notices() {
    let mut f = Fixture::new();
    assert_eq!(
        f.store.team_repository(f.team).unwrap(),
        Some(("/r".into(), "/r/.git".into()))
    );
    let peer = f.peer(0).id;
    let lead = f.lead().id;
    let (a, lease) = f.dispatched("src", 0);

    // Ask and answer: a notice each.
    let read = f.store.assignment(f.team, a).unwrap().unwrap();
    let asked = assignment::ask(f.team(), &Actor::from(f.peer(0)), &read, Body::new("?")).unwrap();
    f.write(a, peer, &asked, None, None).unwrap();
    let (waiting, _) = f.store.work_waiting(f.team).unwrap();
    assert!(waiting[0].question_open);
    let answered = assignment::answer(f.team(), &f.lead(), &read, Body::new("!")).unwrap();
    f.write(a, lead, &answered, None, None).unwrap();
    let (waiting, _) = f.store.work_waiting(f.team).unwrap();
    assert!(!waiting[0].question_open);

    // Hand back: candidate 1 with its path and ref.
    let t = f.hand_back(a, 0, 1);
    f.write(a, peer, &t, Some(lease), Some("refs/descant/t/1/x"))
        .unwrap();
    let read = f.store.assignment(f.team, a).unwrap().unwrap();
    assert_eq!(read.state, State::HandedBack);
    assert_eq!(read.latest, Some((1, commit(1))));

    verify_passed(&mut f, a, &read);

    // Accept: the lease is released, the assignment closed.
    let facts = AcceptFacts {
        contested: f.store.contested_paths(a, 1).unwrap(),
        passed: true,
    };
    let decision = Decision::Accept {
        candidate: Some(1),
        override_reason: None,
    };
    let t = assignment::decide(f.team(), &f.lead(), &read, decision, &facts).unwrap();
    f.write(a, lead, &t, None, None).unwrap();
    assert_eq!(
        f.store.assignment(f.team, a).unwrap().unwrap().state,
        State::Accepted
    );
    assert_eq!(f.store.holding_leases(f.team).unwrap().len(), 0);
    assert_eq!(
        f.store.latest_lease(a, peer).unwrap().unwrap().state,
        LeaseState::Released
    );

    let kinds: Vec<String> = f
        .store
        .events(a, 100)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            "created",
            "dispatched",
            "asked",
            "answered",
            "handed_back",
            "verification_queued",
            "verified",
            "accepted"
        ]
    );
    // Notices: dispatch → peer, ask → lead, answer → peer, hand back → lead, verified → lead
    // (from itself), accept → peer. Each names its event, with its client id.
    let notices: Vec<(i64, i64, String)> = f
        .sql()
        .prepare(
            "SELECT sender, recipient, client_id FROM mail WHERE event IS NOT NULL ORDER BY id",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let (lead_n, peer_n) = (lead.get().cast_signed(), peer.get().cast_signed());
    let pairs: Vec<(i64, i64)> = notices.iter().map(|(from, to, _)| (*from, *to)).collect();
    assert_eq!(
        pairs,
        [
            (lead_n, peer_n),
            (peer_n, lead_n),
            (lead_n, peer_n),
            (peer_n, lead_n),
            (lead_n, lead_n),
            (lead_n, peer_n)
        ]
    );
    for (_, recipient, client_id) in &notices {
        assert!(client_id.starts_with("notice:"), "{client_id}");
        assert!(client_id.ends_with(&format!(":{recipient}")), "{client_id}");
    }
    assert_eq!(f.store.pending_for(peer).unwrap().len(), 3);
    assert_notice_labels(&f);
}

#[test]
fn a_transition_decided_on_a_stale_state_writes_nothing() {
    let mut f = Fixture::new();
    let (a, _) = f.dispatched("src", 0);
    let read = f.store.assignment(f.team, a).unwrap().unwrap();
    let t = assignment::abandon(f.team(), &f.lead(), &read, Reason::new("no").unwrap()).unwrap();
    let before = f.count("SELECT count(*) FROM assignment_event");
    let mails = f.count("SELECT count(*) FROM mail");
    let refused = f.store.write_transition(&Write {
        team: f.team,
        assignment: a,
        actor: Some(f.lead().id),
        sender: None,
        read: State::Created,
        transition: &t,
        lease: None,
        reference: None,
        run_end: None,
    });
    assert!(matches!(refused, Err(StoreError::Stale(_))), "{refused:?}");
    assert_eq!(f.count("SELECT count(*) FROM assignment_event"), before);
    assert_eq!(f.count("SELECT count(*) FROM mail"), mails);
    assert_eq!(f.store.holding_leases(f.team).unwrap().len(), 1);
}

#[test]
fn a_handback_whose_lease_was_superseded_meanwhile_writes_nothing() {
    let mut f = Fixture::new();
    let (a, lease) = f.dispatched("src", 0);
    let peer = f.peer(0).id;
    let t = f.hand_back(a, 0, 1);
    // A reclaim lands between the handback's checks and its write.
    let read = f.store.assignment(f.team, a).unwrap().unwrap();
    let reclaim = assignment::reclaim(
        f.team(),
        &f.lead(),
        &read,
        Holder::StoppedWorker,
        Some(lease),
    )
    .unwrap();
    let lead = f.lead().id;
    f.write(a, lead, &reclaim, None, None).unwrap();
    let refused = f.store.write_transition(&Write {
        team: f.team,
        assignment: a,
        actor: Some(peer),
        sender: None,
        read: State::Dispatched,
        transition: &t,
        lease: Some(lease),
        reference: Some("refs/descant/t/1/x"),
        run_end: None,
    });
    assert!(matches!(refused, Err(StoreError::Stale(_))), "{refused:?}");
    let read = f.store.assignment(f.team, a).unwrap().unwrap();
    assert_eq!((read.state, read.assignee), (State::Created, None));
    assert_eq!(f.count("SELECT count(*) FROM candidate"), 0);

    // Dispatched again, to the other peer: the superseded lease names its successor, and the
    // old holder is refused by domain with its lease.
    let other = f.peer(1).clone();
    let next = f
        .store
        .take_lease(f.team, a, other.id, Isolation::Worktree, 3)
        .unwrap();
    let superseded_by: Option<i64> = f
        .sql()
        .query_row(
            "SELECT superseded_by FROM lease WHERE id = ?1",
            [lease.get().cast_signed()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(superseded_by, Some(next.get().cast_signed()));
    let old = f.store.latest_lease(a, peer).unwrap();
    let handback = Handback::Candidate {
        commit: commit(1),
        paths: Vec::new(),
    };
    let refused = assignment::hand_back(
        f.team(),
        &Actor::from(f.peer(0)),
        &read,
        old.as_ref(),
        handback,
    )
    .unwrap_err();
    assert_eq!(refused.code(), "lease_superseded");
}

#[test]
fn the_store_refuses_a_lease_domain_refuses_and_writes_nothing() {
    let mut f = Fixture::new();
    f.dispatched("src", 0);
    let a = f.create("src/inner");
    let other = f.peer(1).id;
    let refused = f
        .store
        .take_lease(f.team, a, other, Isolation::Worktree, 3)
        .unwrap_err();
    let StoreError::Work(refusal) = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(refusal.code(), "scope_conflict");
    let busy = f
        .store
        .take_lease(f.team, a, f.peer(0).id, Isolation::Worktree, 3)
        .unwrap_err();
    assert!(
        matches!(busy, StoreError::Work(ref r) if r.code() == "writer_busy"),
        "{busy:?}"
    );
    assert_eq!(f.count("SELECT count(*) FROM lease"), 1);
}

#[test]
fn the_unique_indexes_refuse_a_second_holding_lease_and_a_second_notice() {
    let mut f = Fixture::new();
    let (a, _) = f.dispatched("src", 0);
    let conn = f.sql();
    let team = f.team.get().cast_signed();
    let (a, peer, other) = (
        a.get().cast_signed(),
        f.peer(0).id.get().cast_signed(),
        f.peer(1).id.get().cast_signed(),
    );
    let insert = "INSERT INTO lease (team, assignment, holder, level, state)
                  VALUES (?1, ?2, ?3, 'worktree', 'preparing')";
    assert!(
        conn.execute(insert, (team, a, other)).is_err(),
        "a second for the assignment"
    );
    let b = f.create("docs").get().cast_signed();
    assert!(
        conn.execute(insert, (team, b, peer)).is_err(),
        "a second for the holder"
    );
    conn.execute(insert, (team, b, other)).unwrap();

    let (event, recipient): (i64, i64) = conn
        .query_row(
            "SELECT event, recipient FROM mail WHERE event IS NOT NULL",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let again = conn.execute(
        "INSERT INTO mail (team, sender, recipient, client_id, body, state, redelivered, event)
         VALUES (?1, ?2, ?3, 'another', 'x', 'recorded', 0, ?4)",
        (team, 1, recipient, event),
    );
    assert!(
        again.is_err(),
        "a second notice for one event and recipient"
    );
    assert!(
        conn.execute("DELETE FROM assignment_event", []).is_err(),
        "events are append-only"
    );
}

// --- AC-003 for the store: a crash at each write of a transition with its notices. ---

const POINT: &str = "DESCANT_TEST_CRASH_POINT";
const DB: &str = "DESCANT_TEST_WORK_DB";

const STEP: &str = "DESCANT_TEST_WORK_STEP";

/// Run only as the child of a crash test. `setup` writes a team with an assignment dispatched
/// to a peer and exits; `handback` or `abandon` then writes that transition, and dies at the
/// crash point its environment names. As an ordinary test it does nothing.
#[test]
fn work_crash_helper() {
    let (Ok(step), Ok(db)) = (std::env::var(STEP), std::env::var(DB)) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let setup = step == "setup";
    let mut f = Fixture::open(dir, PathBuf::from(&db), setup);
    if setup {
        f.dispatched("src", 0);
        return;
    }
    let a = AssignmentId::new(1);
    let (peer, lead) = (f.peer(0).id, f.lead().id);
    if step == "handback" {
        let lease = f.store.latest_lease(a, peer).unwrap().unwrap().id;
        let t = f.hand_back(a, 0, 1);
        f.write(a, peer, &t, Some(lease), Some("refs/descant/t/1/x"))
            .unwrap();
    } else {
        let read = f.store.assignment(f.team, a).unwrap().unwrap();
        let t =
            assignment::abandon(f.team(), &f.lead(), &read, Reason::new("no").unwrap()).unwrap();
        f.write(a, lead, &t, None, None).unwrap();
    }
}

/// Runs the helper's `setup`, then its `step` with the crash point armed, and reopens the file.
fn crashed_at(step: &str, point: &str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("descant.db");
    let run = |step: &str, point: Option<&str>| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["work_crash_helper", "--exact", "--test-threads=1"])
            .env(DB, &path)
            .env(STEP, step)
            .env_remove(POINT)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(point) = point {
            command.env(POINT, point);
        }
        command.status().unwrap()
    };
    assert!(run("setup", None).success(), "the setup failed");
    let status = run(step, Some(point));
    assert_eq!(
        status.success(),
        point == "none",
        "{step} at {point}: {status:?}"
    );
    Fixture::open(dir, path, false)
}

fn handback_state(f: &Fixture) -> (State, i64, i64, i64) {
    let a = AssignmentId::new(1);
    (
        f.store.assignment(f.team, a).unwrap().unwrap().state,
        f.count("SELECT count(*) FROM candidate"),
        f.count("SELECT count(*) FROM assignment_event WHERE kind = 'handed_back'"),
        f.count(
            "SELECT count(*) FROM mail m JOIN assignment_event e ON e.id = m.event
             WHERE e.kind = 'handed_back'",
        ),
    )
}

#[test]
fn ac_003_a_crash_at_each_write_of_a_handback_leaves_all_of_it_or_none() {
    for point in ["candidate", "state", "event", "notice"] {
        let f = crashed_at("handback", point);
        assert_eq!(
            handback_state(&f),
            (State::Dispatched, 0, 0, 0),
            "crashed at {point}"
        );
        assert_eq!(
            f.store.holding_leases(f.team).unwrap()[0].state,
            LeaseState::Live,
            "crashed at {point}"
        );
    }
    let f = crashed_at("handback", "none");
    assert_eq!(handback_state(&f), (State::HandedBack, 1, 1, 1));
}

#[test]
fn ac_003_a_crash_at_each_write_of_an_abandonment_leaves_all_of_it_or_none() {
    for point in ["state", "lease", "event", "notice"] {
        let f = crashed_at("abandon", point);
        let a = f
            .store
            .assignment(f.team, AssignmentId::new(1))
            .unwrap()
            .unwrap();
        assert_eq!(a.state, State::Dispatched, "crashed at {point}");
        assert_eq!(f.store.holding_leases(f.team).unwrap().len(), 1, "{point}");
        assert_eq!(
            f.count("SELECT count(*) FROM assignment_event WHERE kind = 'abandoned'"),
            0,
            "{point}"
        );
    }
    let f = crashed_at("abandon", "none");
    assert_eq!(f.store.holding_leases(f.team).unwrap().len(), 0);
    assert_eq!(
        f.count(
            "SELECT count(*) FROM mail m JOIN assignment_event e ON e.id = m.event
             WHERE e.kind = 'abandoned'"
        ),
        1
    );
}

#[test]
fn ac_018_the_work_reads_stay_within_100_ms_over_a_long_history() {
    let mut f = Fixture::new();
    let (human, peer) = (f.lead().id, f.peer(0).id);
    f.store
        .record_history(f.team, human, peer, 100_000)
        .unwrap();
    // 250 open: more than a page, every one of which the waiting view names.
    f.store
        .record_assignments(f.team, human, peer, 5_000, 20)
        .unwrap();
    assert_eq!(f.store.record_handbacks(f.team, human).unwrap(), 250);
    let started = Instant::now();
    let open = f
        .store
        .assignments(f.team, true, descant_store::ASSIGNMENT_PAGE)
        .unwrap();
    let (waiting, leases) = f.store.work_waiting(f.team).unwrap();
    let held = f.store.holding_leases(f.team).unwrap();
    let pending = f.store.pending_runs(f.team).unwrap();
    let shown = f.store.open_work(f.team).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(open.len(), 200);
    assert_eq!(waiting.len(), 250);
    assert_eq!(shown.len(), 250);
    let candidate = shown[0].candidate.as_ref().unwrap();
    assert_eq!(
        (candidate.n, candidate.outside, candidate.contested),
        (1, 1, 1)
    );
    assert_eq!(candidate.contested_paths, ["shared"]);
    assert_eq!(shown[0].run.as_ref().unwrap().run.state, "passed");
    assert_eq!((leases.len(), held.len(), pending.len()), (0, 0, 0));
    assert!(
        elapsed < Duration::from_millis(100),
        "the work reads took {elapsed:?}"
    );
}

#[test]
fn a_conversation_only_team_has_no_repository_and_no_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("descant.db");
    let mut store = Store::open(&path).unwrap();
    let (team, _) = store
        .found_team_in(&NewTeam {
            name: "c",
            score: "lead-peer",
            score_text: "",
            prompts: None,
            founder: "lead",
            directory: "/",
            repository: None,
        })
        .unwrap();
    assert_eq!(store.team_repository(team).unwrap(), None);
    assert_eq!(store.assignments(team, false, 10).unwrap().len(), 0);
    assert_eq!(store.work_waiting(team).unwrap(), (Vec::new(), Vec::new()));
    assert_eq!(store.open_work(team).unwrap(), Vec::new());
    drop(store);
    let conn = Connection::open(&path).unwrap();
    for table in [
        "assignment",
        "lease",
        "candidate",
        "verification",
        "assignment_event",
    ] {
        let n: i64 = conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
}

#[test]
fn the_open_reads_go_through_the_partial_index_of_open_assignments() {
    let f = Fixture::new();
    let conn = f.sql();
    let plan = |query: &str| -> String {
        let mut statement = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {query}"))
            .unwrap();
        let rows: Vec<String> = statement
            .query_map([1, 200], |row| row.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.join("; ")
    };
    for query in [
        "SELECT id FROM assignment INDEXED BY assignment_open
         WHERE team = ?1 AND closed_at IS NULL ORDER BY id DESC LIMIT ?2",
        "SELECT a.id FROM assignment a INDEXED BY assignment_open
             LEFT JOIN participant p ON p.id = a.assignee
         WHERE a.team = ?1 AND a.closed_at IS NULL ORDER BY a.id LIMIT ?2",
    ] {
        let plan = plan(query);
        assert!(plan.contains("assignment_open"), "{plan}");
    }
    // The store's own queries name the index, so a change that drops it fails to prepare.
    let source = include_str!("../src/work.rs");
    assert_eq!(source.matches("INDEXED BY assignment_open").count(), 6);
}

#[test]
fn a_run_ends_only_for_the_assignment_it_verifies() {
    let mut f = Fixture::new();
    let (a, lease) = f.dispatched("src", 0);
    let (b, _) = f.dispatched("docs", 1);
    let (lead, peer) = (f.lead().id, f.peer(0).id);
    let t = f.hand_back(a, 0, 1);
    f.write(a, peer, &t, Some(lease), Some("refs/descant/t/1/x"))
        .unwrap();
    let read = f.store.assignment(f.team, a).unwrap().unwrap();
    let run = f.store.next_run_id().unwrap();
    let t = assignment::verify(f.team(), &f.lead(), &read, run).unwrap();
    f.write(a, lead, &t, None, None).unwrap();
    // A result for `a`'s run written against `b` writes nothing.
    let other = f.store.assignment(f.team, b).unwrap().unwrap();
    let t = assignment::verified(&other, lead, run, commit(1), Outcome::Passed);
    let refused = f.store.write_transition(&Write {
        team: f.team,
        assignment: b,
        actor: None,
        sender: Some(lead),
        read: State::Dispatched,
        transition: &t,
        lease: None,
        reference: None,
        run_end: None,
    });
    assert!(matches!(refused, Err(StoreError::Stale(_))), "{refused:?}");
    assert_eq!(f.store.pending_runs(f.team).unwrap().len(), 1);
}

#[test]
fn a_held_assignees_open_assignments_are_read_with_their_dispatchers() {
    let mut f = Fixture::new();
    let (a, _) = f.dispatched("src", 0);
    let peer = f.peer(0).id;
    let lead = f.lead().id;
    assert_eq!(
        f.store.open_assignments_of(f.team, peer).unwrap(),
        vec![(a, Some(lead))]
    );
    assert_eq!(f.store.open_assignments_of(f.team, lead).unwrap(), vec![]);
}
