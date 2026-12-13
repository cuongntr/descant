//! The assignment lifecycle, decided in `domain` (FEAT-004 WP-003; AC-002 at the domain level).

use std::collections::{BTreeMap, BTreeSet};

use descant_domain::assignment::{
    self, AcceptFacts, Act, Actor, Assignment, CommitId, Decision, Event, Handback, Holder, Lease,
    LeaseChange, LeaseState, Reason, Scope, ScopeError, ScopePath, State, Team, Work, WorkRefusal,
    WriterLimit,
};
use descant_domain::authorize::Member;
use descant_domain::ids::{AssignmentId, EventId, LeaseId, ParticipantId, ParticipantKind, RunId};
use descant_domain::mail::{Body, MailKind};
use descant_domain::score::{Isolation, Limits, Right, Role, RoleName, Score};

fn name(text: &str) -> RoleName {
    RoleName::new(text).unwrap()
}

fn role(work: &[Right], message: &[&str], start: &[&str]) -> Role {
    Role {
        may_message: message.iter().map(|r| name(r)).collect(),
        may_start: start.iter().map(|r| name(r)).collect(),
        max_instances: 4,
        work: work.iter().copied().collect(),
        isolation: if work.contains(&Right::Write) {
            Isolation::Worktree
        } else {
            Isolation::None
        },
        ..Role::default()
    }
}

/// A lead with every coordinating right, peers that write, a reviewer that verifies and
/// decides with verification required, and an idle role with no right.
fn score() -> Score {
    let all = [Right::Create, Right::Dispatch, Right::Answer, Right::Decide];
    let roles = BTreeMap::from([
        (
            name("lead"),
            role(
                &all,
                &["peer", "reviewer", "idle"],
                &["peer", "reviewer", "idle"],
            ),
        ),
        (name("peer"), role(&[Right::Write], &["lead"], &[])),
        (
            name("reviewer"),
            Role {
                require_verification: true,
                ..role(&[Right::Verify, Right::Decide], &["lead"], &[])
            },
        ),
        (name("idle"), role(&[], &["lead"], &[])),
    ]);
    let limits = Limits {
        max_participants: 12,
        max_writers: Some(2),
    };
    Score::new(name("lead"), limits, roles).unwrap()
}

fn conversation_only() -> Score {
    let roles = BTreeMap::from([
        (name("lead"), role(&[], &["peer"], &["peer"])),
        (name("peer"), role(&[], &["lead"], &[])),
    ]);
    let limits = Limits {
        max_participants: 8,
        max_writers: None,
    };
    Score::new(name("lead"), limits, roles).unwrap()
}

const LEAD: u64 = 1;
const PEER: u64 = 2;
const OTHER_PEER: u64 = 3;
const REVIEWER: u64 = 4;
const IDLE: u64 = 5;

fn p(id: u64) -> ParticipantId {
    ParticipantId::new(id)
}

fn members() -> Vec<Member> {
    let member = |id: u64, role: &str, kind| Member {
        id: p(id),
        role: name(role),
        kind,
        started_by: (kind == ParticipantKind::Worker).then(|| p(LEAD)),
        held: false,
        retries: 0,
    };
    vec![
        member(LEAD, "lead", ParticipantKind::Human),
        member(PEER, "peer", ParticipantKind::Worker),
        member(OTHER_PEER, "peer", ParticipantKind::Worker),
        member(REVIEWER, "reviewer", ParticipantKind::Worker),
        member(IDLE, "idle", ParticipantKind::Worker),
    ]
}

fn actor(id: u64) -> Actor {
    let m = members().into_iter().find(|m| m.id == p(id)).unwrap();
    Actor::from(&m)
}

fn commit(n: u8) -> CommitId {
    CommitId::new(&format!("{n:02x}").repeat(20)).unwrap()
}

fn assignment(state: State, writable: bool) -> Assignment {
    let dispatched = !matches!(state, State::Created);
    Assignment {
        id: AssignmentId::new(7),
        creator: p(LEAD),
        work: if writable {
            Work::Writable(Scope::new(["src"]).unwrap())
        } else {
            Work::ReadOnly
        },
        base: commit(0),
        state,
        assignee: dispatched.then(|| p(if writable { PEER } else { IDLE })),
        dispatcher: dispatched.then(|| p(LEAD)),
        latest: matches!(state, State::HandedBack | State::Accepted)
            .then(|| writable.then(|| (1, commit(1))))
            .flatten(),
    }
}

fn lease(id: u64, holder: u64, scope: &str, level: Isolation, state: LeaseState) -> Lease {
    Lease {
        id: LeaseId::new(id),
        assignment: AssignmentId::new(100 + id),
        holder: p(holder),
        scope: Scope::new(scope.split(',')).unwrap(),
        level,
        state,
    }
}

fn reason() -> Reason {
    Reason::new("because").unwrap()
}

fn ids(list: &[u64]) -> BTreeSet<ParticipantId> {
    list.iter().map(|id| p(*id)).collect()
}

/// Runs `act` by `who` on `a`, with the facts a test does not vary.
fn run(
    score: &Score,
    who: u64,
    a: &Assignment,
    act: Act,
) -> Result<assignment::Transition, WorkRefusal> {
    let members = members();
    let team = Team {
        score,
        members: &members,
    };
    let me = actor(who);
    let member = |id| members.iter().find(|m| m.id == p(id)).unwrap();
    let live = lease(1, PEER, "src", Isolation::Worktree, LeaseState::Live);
    match act {
        Act::Create => assignment::create(team, &me),
        Act::Dispatch => {
            let to = if matches!(a.work, Work::Writable(_)) {
                PEER
            } else {
                IDLE
            };
            assignment::dispatch(team, &me, a, member(to))
        }
        Act::Ask => assignment::ask(team, &me, a, Body::new("which file?")),
        Act::Answer => assignment::answer(team, &me, a, Body::new("that one")),
        Act::HandBack => {
            let handback = match a.work {
                Work::Writable(_) => Handback::Candidate {
                    commit: commit(2),
                    paths: Vec::new(),
                },
                Work::ReadOnly => Handback::Text(Body::new("done")),
            };
            assignment::hand_back(team, &me, a, Some(&live), handback)
        }
        Act::Verify => assignment::verify(team, &me, a, RunId::new(3)),
        Act::Decide => {
            let decision = Decision::Accept {
                candidate: a.latest.as_ref().map(|(n, _)| *n),
                override_reason: None,
            };
            let facts = AcceptFacts {
                contested: Vec::new(),
                passed: true,
            };
            assignment::decide(team, &me, a, decision, &facts)
        }
        Act::Abandon => assignment::abandon(team, &me, a, reason()),
        Act::Reclaim => assignment::reclaim(team, &me, a, Holder::StoppedWorker, Some(live.id)),
        Act::List => unreachable!("listing is no transition"),
    }
}

/// The state each act starts from, and whether the assignment is writable.
fn start_of(act: Act) -> (State, bool) {
    match act {
        Act::Create | Act::Dispatch | Act::Abandon => (State::Created, true),
        Act::Ask | Act::Answer | Act::HandBack | Act::Reclaim => (State::Dispatched, true),
        Act::Verify | Act::Decide => (State::HandedBack, true),
        Act::List => unreachable!("listing is no transition"),
    }
}

const ACTS: [Act; 9] = [
    Act::Create,
    Act::Dispatch,
    Act::Ask,
    Act::Answer,
    Act::HandBack,
    Act::Verify,
    Act::Decide,
    Act::Abandon,
    Act::Reclaim,
];

/// Who may do each act under [`score`]: by right, or as the assignee, or as the creator.
fn allowed(act: Act) -> &'static [u64] {
    match act {
        Act::Create | Act::Dispatch | Act::Answer | Act::Reclaim => &[LEAD],
        Act::Ask | Act::HandBack => &[PEER],
        Act::Verify => &[REVIEWER],
        Act::Decide | Act::Abandon => &[LEAD, REVIEWER],
        Act::List => unreachable!("listing is no transition"),
    }
}

#[test]
fn ac_002_every_act_without_its_right_is_refused_with_work_not_allowed() {
    let score = score();
    for act in ACTS {
        let (state, writable) = start_of(act);
        let a = assignment(state, writable);
        for who in [LEAD, PEER, OTHER_PEER, REVIEWER, IDLE] {
            let result = run(&score, who, &a, act);
            if allowed(act).contains(&who) {
                assert!(result.is_ok(), "{act:?} by {who}: {result:?}");
            } else {
                let refusal = result.expect_err(&format!("{act:?} by {who}"));
                assert_eq!(refusal.code(), "work_not_allowed", "{act:?} by {who}");
            }
        }
    }
}

#[test]
fn g_008_a_conversation_only_team_refuses_every_act() {
    let score = conversation_only();
    for act in ACTS {
        let (state, writable) = start_of(act);
        let a = assignment(state, writable);
        for who in [LEAD, PEER] {
            let refusal = run(&score, who, &a, act).expect_err(&format!("{act:?}"));
            assert_eq!(refusal.code(), "work_not_allowed", "{act:?} by {who}");
        }
    }
}

#[test]
fn each_act_outside_its_states_is_wrong_state() {
    let score = score();
    for act in ACTS {
        let (from, _) = start_of(act);
        let also = match act {
            Act::Abandon => vec![State::Created, State::Dispatched],
            Act::Create | Act::List => State::ALL.to_vec(),
            Act::Dispatch
            | Act::Ask
            | Act::Answer
            | Act::HandBack
            | Act::Verify
            | Act::Decide
            | Act::Reclaim => vec![from],
        };
        for state in State::ALL {
            if also.contains(&state) {
                continue;
            }
            // Its assignee stays as it was, as after a reclaim: the state alone refuses.
            let a = Assignment {
                assignee: Some(p(PEER)),
                dispatcher: Some(p(LEAD)),
                ..assignment(state, true)
            };
            let who = allowed(act)[0];
            let refusal = run(&score, who, &a, act).expect_err(&format!("{act:?} in {state}"));
            assert_eq!(
                refusal,
                WorkRefusal::WrongState { act, state },
                "{act:?} in {state}"
            );
        }
    }
}

/// `(act, by, next state, event kind, notices, lease)`.
type Row<'a> = (Act, u64, State, &'a str, &'a [u64], LeaseChange);

#[test]
fn each_allowed_act_yields_its_event_its_next_state_and_its_notices() {
    let score = score();
    // (act, who, next, event kind, notices, lease)
    let rows: [Row<'_>; 9] = [
        (
            Act::Create,
            LEAD,
            State::Created,
            "created",
            &[],
            LeaseChange::Keep,
        ),
        (
            Act::Dispatch,
            LEAD,
            State::Dispatched,
            "dispatched",
            &[PEER],
            LeaseChange::Keep,
        ),
        // ask: the dispatcher and every live participant that may answer, folded
        (
            Act::Ask,
            PEER,
            State::Dispatched,
            "asked",
            &[LEAD],
            LeaseChange::Keep,
        ),
        (
            Act::Answer,
            LEAD,
            State::Dispatched,
            "answered",
            &[PEER],
            LeaseChange::Keep,
        ),
        // hand back: the dispatcher and every live participant that may decide
        (
            Act::HandBack,
            PEER,
            State::HandedBack,
            "handed_back",
            &[LEAD, REVIEWER],
            LeaseChange::Keep,
        ),
        (
            Act::Verify,
            REVIEWER,
            State::HandedBack,
            "verification_queued",
            &[],
            LeaseChange::Keep,
        ),
        (
            Act::Decide,
            LEAD,
            State::Accepted,
            "accepted",
            &[PEER],
            LeaseChange::Release,
        ),
        (
            Act::Abandon,
            LEAD,
            State::Abandoned,
            "abandoned",
            &[],
            LeaseChange::Release,
        ),
        (
            Act::Reclaim,
            LEAD,
            State::Created,
            "reclaimed",
            &[PEER],
            LeaseChange::Supersede,
        ),
    ];
    for (act, who, next, kind, notices, lease) in rows {
        let (state, writable) = start_of(act);
        let t = run(&score, who, &assignment(state, writable), act).unwrap();
        assert_eq!(t.next, next, "{act:?}");
        assert_eq!(t.event.kind(), kind, "{act:?}");
        assert_eq!(t.notices, ids(notices), "{act:?}");
        assert_eq!(t.lease, lease, "{act:?}");
    }
}

#[test]
fn ac_025_each_events_notice_has_its_kind_and_its_reply() {
    let score = score();
    // (act, who, the notice's kind, the kind of the event it replies to)
    let rows = [
        (Act::Create, LEAD, MailKind::Note, None),
        (Act::Dispatch, LEAD, MailKind::Task, None),
        (Act::Ask, PEER, MailKind::Ask, None),
        (Act::Answer, LEAD, MailKind::Note, Some("asked")),
        (Act::HandBack, PEER, MailKind::Handback, None),
        (Act::Verify, REVIEWER, MailKind::Note, None),
        (Act::Decide, LEAD, MailKind::Note, Some("handed_back")),
        (Act::Abandon, LEAD, MailKind::Note, None),
        (Act::Reclaim, LEAD, MailKind::Note, None),
    ];
    for (act, who, kind, replies_to) in rows {
        let (state, writable) = start_of(act);
        let t = run(&score, who, &assignment(state, writable), act).unwrap();
        assert_eq!(t.event.notice_kind(), kind, "{act:?}");
        assert_eq!(t.replies_to, replies_to, "{act:?}");
    }
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let a = assignment(State::HandedBack, true);
    let facts = AcceptFacts {
        contested: Vec::new(),
        passed: true,
    };
    let sent_back =
        assignment::decide(team, &actor(LEAD), &a, Decision::SendBack(reason()), &facts).unwrap();
    assert_eq!(
        (sent_back.event.notice_kind(), sent_back.replies_to),
        (MailKind::Rework, Some("handed_back"))
    );
    let abandoned =
        assignment::decide(team, &actor(LEAD), &a, Decision::Abandon(reason()), &facts).unwrap();
    assert_eq!(
        (abandoned.event.notice_kind(), abandoned.replies_to),
        (MailKind::Note, Some("handed_back"))
    );
}

#[test]
fn a_decision_reaches_the_assignee_and_the_dispatcher_but_never_the_decider() {
    let score = score();
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let a = assignment(State::HandedBack, true);
    let facts = AcceptFacts {
        contested: Vec::new(),
        passed: true,
    };
    for (who, notices) in [(REVIEWER, &[PEER, LEAD][..]), (LEAD, &[PEER][..])] {
        let send_back = Decision::SendBack(reason());
        let t = assignment::decide(team, &actor(who), &a, send_back, &facts).unwrap();
        assert_eq!(t.next, State::Dispatched);
        assert_eq!(t.lease, LeaseChange::Keep);
        assert_eq!(t.notices, ids(notices), "by {who}");
        let t =
            assignment::decide(team, &actor(who), &a, Decision::Abandon(reason()), &facts).unwrap();
        assert_eq!((t.next, t.lease), (State::Abandoned, LeaseChange::Release));
    }
}

#[test]
fn a_verification_result_goes_to_its_requester_even_when_it_is_the_actor() {
    let a = assignment(State::HandedBack, true);
    let t = assignment::verified(
        &a,
        p(REVIEWER),
        RunId::new(3),
        commit(1),
        assignment::Outcome::Passed,
    );
    assert_eq!(t.notices, ids(&[REVIEWER]));
    assert_eq!(t.next, State::HandedBack);
}

#[test]
fn the_creator_abandons_its_own_and_a_decider_any_but_never_a_handed_back_one() {
    let score = score();
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let mut a = assignment(State::Dispatched, true);
    let t = assignment::abandon(team, &actor(REVIEWER), &a, reason()).unwrap();
    assert_eq!(t.notices, ids(&[PEER, LEAD]));
    a.state = State::HandedBack;
    let refusal = assignment::abandon(team, &actor(LEAD), &a, reason()).unwrap_err();
    assert_eq!(refusal.code(), "wrong_state");
}

#[test]
fn writable_work_goes_only_to_a_role_that_writes() {
    let score = score();
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let a = assignment(State::Created, true);
    for to in [LEAD, REVIEWER, IDLE] {
        let member = members.iter().find(|m| m.id == p(to)).unwrap();
        let refusal = assignment::dispatch(team, &actor(LEAD), &a, member).unwrap_err();
        assert_eq!(refusal.code(), "work_not_allowed", "to {to}");
    }
    // Read-only work goes to any participant whose role has a work right, the Human's among
    // them; a role with none lists no work tool, so it takes no assignment.
    let a = assignment(State::Created, false);
    for member in &members {
        let result = assignment::dispatch(team, &actor(LEAD), &a, member);
        if member.id == p(IDLE) {
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code(), "work_not_allowed");
            assert!(refusal.to_string().contains("no work right"), "{refusal}");
        } else {
            result.unwrap();
        }
    }
}

/// A role's acts, which its tools list: those its rights give, and for a role with any right
/// asking, handing back and listing; none for a role without rights or in a conversation-only
/// team. `may_act` refuses every other act before the assignment is read.
#[test]
fn a_roles_acts_are_those_its_rights_and_being_an_assignee_give() {
    let score = score();
    let acts =
        |role: &str| -> Vec<Act> { assignment::acts(&score, &name(role)).into_iter().collect() };
    assert_eq!(
        acts("lead"),
        [
            Act::Create,
            Act::Dispatch,
            Act::Ask,
            Act::Answer,
            Act::HandBack,
            Act::Decide,
            Act::Abandon,
            Act::Reclaim,
            Act::List
        ]
    );
    assert_eq!(acts("peer"), [Act::Ask, Act::HandBack, Act::List]);
    assert_eq!(
        acts("reviewer"),
        [
            Act::Ask,
            Act::HandBack,
            Act::Verify,
            Act::Decide,
            Act::Abandon,
            Act::List
        ]
    );
    assert_eq!(acts("idle"), []);
    assert_eq!(acts("nobody"), []);
    let without = conversation_only();
    for role in ["lead", "peer"] {
        assert!(assignment::acts(&without, &name(role)).is_empty());
    }

    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    for who in [LEAD, PEER, OTHER_PEER, REVIEWER, IDLE] {
        let me = actor(who);
        let given = assignment::acts(&score, &me.role);
        for act in ACTS.into_iter().chain([Act::List]) {
            let result = assignment::may_act(team, &me, act);
            if given.contains(&act) {
                assert_eq!(result, Ok(()), "{act:?} by {who}");
            } else {
                let refusal = result.expect_err(&format!("{act:?} by {who}"));
                assert_eq!(refusal.code(), "work_not_allowed", "{act:?} by {who}");
            }
        }
    }
    let team = Team {
        score: &without,
        members: &members,
    };
    let refusal = assignment::may_act(team, &actor(LEAD), Act::Ask).unwrap_err();
    assert!(refusal.to_string().contains("no work rules"), "{refusal}");
}

#[test]
fn a_handback_is_refused_for_its_kind_its_lease_and_no_change() {
    let score = score();
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let me = actor(PEER);
    let a = assignment(State::Dispatched, true);
    let live = lease(1, PEER, "src", Isolation::Worktree, LeaseState::Live);
    let candidate = |c| Handback::Candidate {
        commit: c,
        paths: Vec::new(),
    };

    let text = Handback::Text(Body::new("done"));
    let refusal = assignment::hand_back(team, &me, &a, Some(&live), text).unwrap_err();
    assert_eq!(refusal.code(), "work_not_allowed");

    let refusal = assignment::hand_back(team, &me, &a, Some(&live), candidate(commit(0)));
    assert_eq!(refusal.unwrap_err(), WorkRefusal::NoChange(commit(0)));

    let mut again = a.clone();
    again.latest = Some((1, commit(1)));
    let refusal = assignment::hand_back(team, &me, &again, Some(&live), candidate(commit(1)));
    assert_eq!(refusal.unwrap_err().code(), "no_change");
    let t = assignment::hand_back(team, &me, &again, Some(&live), candidate(commit(2))).unwrap();
    match t.event {
        Event::HandedBack { candidate, .. } => assert_eq!(candidate, Some(2)),
        other => panic!("{other:?}"),
    }

    let preparing = Lease {
        state: LeaseState::Preparing,
        ..live.clone()
    };
    let refusal = assignment::hand_back(team, &me, &a, Some(&preparing), candidate(commit(2)));
    assert_eq!(refusal.unwrap_err().code(), "work_not_allowed");
    let refusal = assignment::hand_back(team, &me, &a, None, candidate(commit(2)));
    assert_eq!(refusal.unwrap_err().code(), "work_not_allowed");
}

#[test]
fn ac_012_a_superseded_holder_is_refused_with_its_lease() {
    let score = score();
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let old = lease(9, PEER, "src", Isolation::Worktree, LeaseState::Superseded);
    // Reclaimed and dispatched again to another peer, or still created: refused either way.
    let mut a = assignment(State::Dispatched, true);
    a.assignee = Some(p(OTHER_PEER));
    for state in [State::Created, State::Dispatched] {
        a.state = state;
        let handback = Handback::Candidate {
            commit: commit(2),
            paths: Vec::new(),
        };
        let refusal = assignment::hand_back(team, &actor(PEER), &a, Some(&old), handback);
        assert_eq!(
            refusal.unwrap_err(),
            WorkRefusal::LeaseSuperseded(LeaseId::new(9))
        );
    }
}

#[test]
fn reclaim_needs_a_proven_stop() {
    let score = score();
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let a = assignment(State::Dispatched, true);
    for holder in [Holder::RunningWorker, Holder::Human] {
        let refusal = assignment::reclaim(team, &actor(LEAD), &a, holder, None).unwrap_err();
        assert_eq!(refusal, WorkRefusal::HolderRunning(p(PEER)));
    }
}

#[test]
fn acceptance_names_the_latest_and_needs_an_override_for_what_the_design_lists() {
    let score = score();
    let members = members();
    let team = Team {
        score: &score,
        members: &members,
    };
    let a = assignment(State::HandedBack, true);
    let accept = |candidate, why: Option<Reason>| Decision::Accept {
        candidate,
        override_reason: why,
    };
    let clean = AcceptFacts {
        contested: Vec::new(),
        passed: false,
    };
    let contested = AcceptFacts {
        contested: vec!["docs/x".into()],
        passed: false,
    };

    let refusal = assignment::decide(team, &actor(LEAD), &a, accept(Some(2), None), &clean);
    assert_eq!(
        refusal.unwrap_err(),
        WorkRefusal::NotLatest { latest: Some(1) }
    );

    // The lead's role does not require verification: an unverified, uncontested candidate is
    // accepted, and the record says it was not verified.
    let t = assignment::decide(team, &actor(LEAD), &a, accept(Some(1), None), &clean).unwrap();
    assert_eq!(
        t.event,
        Event::Accepted {
            candidate: Some(1),
            overridden: None,
            verified: false
        }
    );

    // The reviewer's does (AC-007), and a contested path needs one for anybody (REQ-022).
    let refusal = assignment::decide(
        team,
        &actor(REVIEWER),
        &a,
        accept(Some(1), None),
        &contested,
    );
    assert_eq!(refusal.unwrap_err().code(), "override_needed");
    let refusal = assignment::decide(team, &actor(LEAD), &a, accept(Some(1), None), &contested);
    let WorkRefusal::OverrideNeeded(causes) = refusal.unwrap_err() else {
        panic!("not override_needed")
    };
    assert_eq!(causes.len(), 1);

    let t = assignment::decide(
        team,
        &actor(REVIEWER),
        &a,
        accept(Some(1), Some(reason())),
        &contested,
    )
    .unwrap();
    let Event::Accepted {
        overridden: Some((covered, _)),
        verified: false,
        ..
    } = &t.event
    else {
        panic!("{:?}", t.event)
    };
    assert_eq!(covered.len(), 2);
    assert!(
        t.event
            .details()
            .contains(r#""override_covers":["contested","unverified"]"#)
    );

    let passed = AcceptFacts {
        contested: Vec::new(),
        passed: true,
    };
    let t = assignment::decide(team, &actor(REVIEWER), &a, accept(Some(1), None), &passed).unwrap();
    let needless = accept(Some(1), Some(reason()));
    let t2 = assignment::decide(team, &actor(LEAD), &a, needless, &passed).unwrap();
    assert!(
        !t2.event.details().contains("override"),
        "{}",
        t2.event.details()
    );
    assert!(t.event.details().contains(r#""verified":true"#));
}

#[test]
fn ac_009_leases_refuse_in_the_designs_order() {
    let src = Scope::new(["src"]).unwrap();
    let worktree = Isolation::Worktree;
    let none = Isolation::None;

    let held = [lease(1, PEER, "src/a", worktree, LeaseState::Live)];
    assert_eq!(
        assignment::take_lease(&held, p(PEER), &Scope::new(["docs"]).unwrap(), worktree, 3),
        Err(WorkRefusal::WriterBusy {
            holder: p(PEER),
            assignment: AssignmentId::new(101)
        })
    );
    let refusal = assignment::take_lease(&held, p(OTHER_PEER), &src, worktree, 3).unwrap_err();
    assert_eq!(
        refusal,
        WorkRefusal::ScopeConflict {
            path: ScopePath::new("src").unwrap(),
            other_path: ScopePath::new("src/a").unwrap(),
            other: AssignmentId::new(101),
        }
    );
    assert!(refusal.to_string().contains("`src/a`"), "{refusal}");
    let docs = Scope::new(["docs"]).unwrap();
    assert_eq!(
        assignment::take_lease(&held, p(OTHER_PEER), &docs, none, 3),
        Err(WorkRefusal::WriterLimit(WriterLimit::LevelNone {
            holder: p(PEER)
        }))
    );
    let at_none = [lease(1, PEER, "src/a", none, LeaseState::Preparing)];
    assert_eq!(
        assignment::take_lease(&at_none, p(OTHER_PEER), &docs, worktree, 3),
        Err(WorkRefusal::WriterLimit(WriterLimit::LevelNone {
            holder: p(PEER)
        }))
    );
    // A limit of two: the third is refused, naming the limit.
    let two = [
        lease(1, PEER, "src", worktree, LeaseState::Live),
        lease(2, OTHER_PEER, "docs", worktree, LeaseState::Preparing),
    ];
    let tests = Scope::new(["tests"]).unwrap();
    assert_eq!(
        assignment::take_lease(&two, p(REVIEWER), &tests, worktree, 2),
        Err(WorkRefusal::WriterLimit(WriterLimit::Max(2)))
    );
    // Released and superseded leases hold nothing.
    let gone = [
        lease(1, PEER, ".", none, LeaseState::Released),
        lease(2, OTHER_PEER, ".", none, LeaseState::Superseded),
    ];
    assignment::take_lease(&gone, p(PEER), &src, none, 1).unwrap();
}

#[test]
fn scope_paths_are_normal_and_overlap_by_component() {
    for bad in ["", "/etc", "a//b", "./a", "a/./b", "../a", "a/..", "a\0b"] {
        assert!(
            matches!(ScopePath::new(bad), Err(ScopeError::NotNormal(_))),
            "{bad:?}"
        );
    }
    assert_eq!(Scope::new([]).unwrap_err(), ScopeError::Empty);
    assert_eq!(ScopePath::new("src/").unwrap().as_str(), "src");
    let src = ScopePath::new("src").unwrap();
    assert!(src.overlaps(&ScopePath::new("src/a/b").unwrap()));
    assert!(!src.overlaps(&ScopePath::new("srcs").unwrap()));
    assert!(ScopePath::all().overlaps(&src));
    assert!(src.contains("src/x.rs"));
    assert!(!src.contains("src.rs"));
}

#[test]
fn ac_011_outside_paths_are_contested_only_where_another_writer_or_candidate_is() {
    let mine = Scope::new(["src"]).unwrap();
    let theirs = Scope::new(["docs"]).unwrap();
    let open: BTreeSet<String> = ["README"].iter().map(ToString::to_string).collect();
    let paths: Vec<String> = ["src/a", "docs/b", "README", "LICENSE"]
        .iter()
        .map(ToString::to_string)
        .collect();
    let marked = assignment::changed_paths(&paths, &mine, &[&theirs], &open);
    let flags: Vec<(bool, bool)> = marked.iter().map(|c| (c.outside, c.contested)).collect();
    assert_eq!(
        flags,
        [(false, false), (true, true), (true, true), (true, false)]
    );
}

#[test]
fn a_notice_is_a_sentence_then_the_event_as_json_with_the_text_escaped() {
    let text = Body::new("why \"this\"?\nand\\that\u{1}");
    let event = Event::Asked(text);
    let body = event.notice(AssignmentId::new(7), EventId::new(42), Some(p(PEER)));
    let (sentence, json) = body.as_str().split_once('\n').unwrap();
    assert_eq!(sentence, "A question on assignment 7.");
    assert_eq!(
        json,
        r#"{"assignment":7,"event":42,"kind":"asked","by":2,"details":{"text":"why \"this\"?\nand\\that\u0001"}}"#
    );
    assert_eq!(
        assignment::notice_client_id(EventId::new(42), p(PEER)),
        "notice:42:2"
    );
    assert_eq!(assignment::branch("t", AssignmentId::new(7)), "descant/t/7");
}

#[test]
fn a_reason_or_answer_never_shows_in_debug() {
    let secret = "the secret plan";
    let shown = format!(
        "{:?} {:?}",
        Reason::new(secret).unwrap(),
        Event::Answered(Body::new(secret))
    );
    assert!(!shown.contains(secret), "{shown}");
    assert!(Reason::new("  ").is_none());
}

/// One value of every refusal, so a code added to the enum must be added here.
fn one_of_each() -> Vec<WorkRefusal> {
    use WorkRefusal as R;
    let all = vec![
        R::NotARepository,
        R::WorkNotAllowed {
            act: Act::Create,
            why: "w".into(),
        },
        R::UnknownAssignment(3),
        R::WrongState {
            act: Act::Ask,
            state: State::Created,
        },
        R::WriterBusy {
            holder: p(2),
            assignment: AssignmentId::new(1),
        },
        R::ScopeConflict {
            path: ScopePath::all(),
            other_path: ScopePath::all(),
            other: AssignmentId::new(1),
        },
        R::WriterLimit(WriterLimit::Max(3)),
        R::CopyUnusable("x".into()),
        R::CopyTampered("x".into()),
        R::CopyDirty(vec!["a".into()]),
        R::WrongBranch {
            expected: "descant/t/1".into(),
        },
        R::NotHead { head: commit(1) },
        R::NotDescendant { base: commit(0) },
        R::NoChange(commit(0)),
        R::NotLatest { latest: Some(1) },
        R::OverrideNeeded(vec![assignment::OverrideCause::Unverified]),
        R::HolderRunning(p(2)),
        R::LeaseSuperseded(LeaseId::new(1)),
    ];
    // An exhaustive match: a new variant fails to compile until it is listed above.
    for refusal in &all {
        match refusal {
            R::NotARepository
            | R::WorkNotAllowed { .. }
            | R::UnknownAssignment(_)
            | R::WrongState { .. }
            | R::WriterBusy { .. }
            | R::ScopeConflict { .. }
            | R::WriterLimit(_)
            | R::CopyUnusable(_)
            | R::CopyTampered(_)
            | R::CopyDirty(_)
            | R::WrongBranch { .. }
            | R::NotHead { .. }
            | R::NotDescendant { .. }
            | R::NoChange(_)
            | R::NotLatest { .. }
            | R::OverrideNeeded(_)
            | R::HolderRunning(_)
            | R::LeaseSuperseded(_) => {}
        }
    }
    all
}

#[test]
fn the_refusal_codes_are_the_designs_closed_list_each_with_words() {
    let codes: Vec<&str> = one_of_each().iter().map(WorkRefusal::code).collect();
    assert_eq!(codes, WorkRefusal::CODES);
    for refusal in one_of_each() {
        assert_ne!(refusal.to_string(), "", "{}", refusal.code());
    }
    let unique: BTreeSet<&str> = WorkRefusal::CODES.into_iter().collect();
    assert_eq!(unique.len(), WorkRefusal::CODES.len());
}

#[test]
fn states_and_commits_round_trip_their_names() {
    for state in State::ALL {
        assert_eq!(State::named(state.name()), Some(state));
    }
    for state in LeaseState::ALL {
        assert_eq!(LeaseState::named(state.name()), Some(state));
    }
    assert!(CommitId::new(&"a".repeat(40)).is_some());
    assert!(CommitId::new(&"a".repeat(64)).is_some());
    for bad in [
        "A".repeat(40),
        "a".repeat(39),
        "g".repeat(40),
        String::new(),
    ] {
        assert!(CommitId::new(&bad).is_none(), "{bad}");
    }
}

#[test]
fn ac_013_each_open_assignment_and_holding_lease_waits_with_its_reason_and_party() {
    use descant_domain::waiting::{self, AssignmentFacts, LeaseFacts, Party, Subject};
    let a = |id: u64, state, assignee, question_open, verifying| AssignmentFacts {
        id: AssignmentId::new(id),
        state,
        assignee,
        question_open,
        verifying,
    };
    let assignments = [
        a(1, State::Created, None, false, false),
        a(2, State::Dispatched, Some((p(PEER), false)), false, false),
        a(3, State::Dispatched, Some((p(PEER), false)), true, false),
        a(4, State::Dispatched, Some((p(PEER), true)), true, false),
        a(5, State::HandedBack, Some((p(PEER), false)), false, true),
        a(6, State::HandedBack, Some((p(PEER), true)), false, false),
        a(7, State::Accepted, Some((p(PEER), false)), false, false),
        a(8, State::Abandoned, None, false, false),
    ];
    let l = |id: u64, state, holder_stopped| LeaseFacts {
        id: LeaseId::new(id),
        assignment: AssignmentId::new(id),
        state,
        holder_stopped,
    };
    let leases = [
        l(1, LeaseState::Preparing, false),
        l(2, LeaseState::Live, true),
        l(3, LeaseState::Live, false),
        l(4, LeaseState::Released, true),
        l(5, LeaseState::Superseded, true),
    ];
    let seen: Vec<(Subject, &str, Party)> = waiting::work(&assignments, &leases)
        .iter()
        .map(|item| (item.subject, item.reason.code(), item.party))
        .collect();
    let at = |n| Subject::Assignment(AssignmentId::new(n));
    let lease_at = |n| Subject::Lease(LeaseId::new(n));
    assert_eq!(
        seen,
        [
            (at(1), "not_dispatched", Party::Roles(Right::Dispatch)),
            (at(2), "being_worked_on", Party::Participant(p(PEER))),
            (at(3), "asked", Party::Roles(Right::Answer)),
            (at(4), "holder_stopped", Party::Roles(Right::Dispatch)),
            (at(5), "verifying", Party::Descant),
            (at(6), "to_be_decided", Party::Roles(Right::Decide)),
            (lease_at(1), "dispatching", Party::Descant),
            (
                lease_at(2),
                "lease_holder_stopped",
                Party::Roles(Right::Dispatch)
            ),
        ]
    );
    for item in waiting::work(&assignments, &leases) {
        assert_ne!(item.reason.to_string(), "", "{}", item.reason.code());
    }
}

#[test]
fn assignments_are_listed_only_in_a_team_with_work_rules() {
    let members = members();
    let with = score();
    let team = Team {
        score: &with,
        members: &members,
    };
    assert_eq!(assignment::list(team, &actor(PEER)), Ok(()));
    let without = conversation_only();
    let team = Team {
        score: &without,
        members: &members,
    };
    let refusal = assignment::list(team, &actor(LEAD)).unwrap_err();
    assert_eq!(refusal.code(), "work_not_allowed");
    assert!(refusal.to_string().contains("no work rules"), "{refusal}");
}
