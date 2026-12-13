//! The rights the shipped scores give, as `domain::assignment` applies them (AC-014, the rights
//! part; brief decision 7 and REQ-008).

use descant_domain::assignment::{
    self, AcceptFacts, Actor, Assignment, CommitId, Decision, Scope, State, Team, Work,
};
use descant_domain::authorize::Member;
use descant_domain::ids::{AssignmentId, ParticipantId, ParticipantKind, RunId};
use descant_domain::score::{Right, RoleName, Score};

fn shipped(which: &str) -> Score {
    let text = descant_score::shipped(which).unwrap();
    descant_score::check_with(text, &descant_score::shipped_prompts(which))
        .unwrap()
        .score
}

fn member(id: u64, role: &str, kind: ParticipantKind) -> Member {
    Member {
        id: ParticipantId::new(id),
        role: RoleName::new(role).unwrap(),
        kind,
        started_by: None,
        held: false,
        retries: 0,
    }
}

fn handed_back() -> Assignment {
    let commit = |c: char| CommitId::new(&c.to_string().repeat(40)).unwrap();
    Assignment {
        id: AssignmentId::new(1),
        creator: ParticipantId::new(1),
        work: Work::Writable(Scope::new(["src"]).unwrap()),
        base: commit('0'),
        state: State::HandedBack,
        assignee: Some(ParticipantId::new(3)),
        dispatcher: Some(ParticipantId::new(2)),
        latest: Some((1, commit('1'))),
    }
}

/// The rights each role of a score has, as `domain` asks them.
fn rights(score: &Score, role: &str) -> Vec<Right> {
    Right::ALL
        .into_iter()
        .filter(|r| score.may(&RoleName::new(role).unwrap(), *r))
        .collect()
}

#[test]
fn under_slp_the_lead_coordinates_and_decides_the_peers_write_the_supervisor_watches() {
    let score = shipped("slp");
    assert_eq!(rights(&score, "supervisor"), []);
    assert_eq!(
        rights(&score, "lead"),
        [
            Right::Create,
            Right::Dispatch,
            Right::Answer,
            Right::Decide,
            Right::Verify
        ]
    );
    assert_eq!(rights(&score, "peer"), [Right::Write]);

    let members = [
        member(1, "supervisor", ParticipantKind::Human),
        member(2, "lead", ParticipantKind::Worker),
        member(3, "peer", ParticipantKind::Worker),
    ];
    let team = Team {
        score: &score,
        members: &members,
    };
    let refused = assignment::create(team, &Actor::from(&members[0])).unwrap_err();
    assert_eq!(refused.code(), "work_not_allowed");
    let accept = Decision::Accept {
        candidate: Some(1),
        override_reason: None,
    };
    let facts = AcceptFacts::default();
    // The lead does not require verification under slp.
    assignment::decide(
        team,
        &Actor::from(&members[1]),
        &handed_back(),
        accept,
        &facts,
    )
    .unwrap();
}

#[test]
fn under_lead_reviewer_only_the_reviewer_decides_and_it_needs_a_passed_verification() {
    let score = shipped("lead-reviewer");
    assert_eq!(
        rights(&score, "lead"),
        [Right::Create, Right::Dispatch, Right::Answer]
    );
    assert_eq!(rights(&score, "peer"), [Right::Write]);
    assert_eq!(rights(&score, "reviewer"), [Right::Decide, Right::Verify]);

    let members = [
        member(1, "lead", ParticipantKind::Human),
        member(2, "reviewer", ParticipantKind::Worker),
        member(3, "peer", ParticipantKind::Worker),
    ];
    let team = Team {
        score: &score,
        members: &members,
    };
    let (lead, reviewer) = (Actor::from(&members[0]), Actor::from(&members[1]));
    let a = handed_back();
    let accept = || Decision::Accept {
        candidate: Some(1),
        override_reason: None,
    };
    let unverified = AcceptFacts::default();
    let refused = assignment::decide(team, &lead, &a, accept(), &unverified).unwrap_err();
    assert_eq!(refused.code(), "work_not_allowed");
    let refused = assignment::verify(team, &lead, &a, RunId::new(1)).unwrap_err();
    assert_eq!(refused.code(), "work_not_allowed");
    assignment::verify(team, &reviewer, &a, RunId::new(1)).unwrap();
    let refused = assignment::decide(team, &reviewer, &a, accept(), &unverified).unwrap_err();
    assert_eq!(refused.code(), "override_needed");
    let passed = AcceptFacts {
        contested: Vec::new(),
        passed: true,
    };
    assignment::decide(team, &reviewer, &a, accept(), &passed).unwrap();
}
