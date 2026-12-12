//! The shipped scores check clean and say what the designs' tables say (FEAT-002 design,
//! "Shipped scores"; FEAT-004 design, "Work rules in a score").

use std::collections::BTreeSet;

use descant_domain::score::{DEFAULT_MAX_WRITERS, Isolation, Right, RoleName, Score};

fn name(text: &str) -> RoleName {
    RoleName::new(text).unwrap()
}

fn shipped(which: &str) -> Score {
    let text = descant_score::shipped(which).unwrap();
    descant_score::check(text).unwrap_or_else(|f| panic!("{which}: {f:?}"))
}

/// Every ordered pair (from, to) the score allows on a route.
fn pairs(score: &Score, start: bool) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for from in score.roles().keys() {
        for to in score.roles().keys() {
            let allowed = if start {
                score.may_start(from, to)
            } else {
                score.may_message(from, to)
            };
            if allowed {
                out.insert((from.to_string(), to.to_string()));
            }
        }
    }
    out
}

fn set(list: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

/// `(score, founder, messages, starts, (started role, at most))`, as the design's table.
type Row<'a> = (
    &'a str,
    &'a str,
    &'a [(&'a str, &'a str)],
    &'a [(&'a str, &'a str)],
    &'a [(&'a str, u32)],
);

const TABLE: [Row<'static>; 5] = [
    (
        "slp",
        "supervisor",
        &[
            ("supervisor", "lead"),
            ("lead", "supervisor"),
            ("lead", "peer"),
            ("peer", "lead"),
            ("peer", "peer"),
        ],
        &[("supervisor", "lead"), ("lead", "peer")],
        &[("lead", 1), ("peer", 4)],
    ),
    (
        "lead-reviewer",
        "lead",
        &[
            ("lead", "peer"),
            ("lead", "reviewer"),
            ("peer", "lead"),
            ("peer", "peer"),
            ("peer", "reviewer"),
            ("reviewer", "lead"),
            ("reviewer", "peer"),
        ],
        &[("lead", "peer"), ("lead", "reviewer")],
        &[("peer", 4), ("reviewer", 1)],
    ),
    (
        "lead-peer",
        "lead",
        &[("lead", "peer"), ("peer", "lead"), ("peer", "peer")],
        &[("lead", "peer")],
        &[("peer", 4)],
    ),
    (
        "council",
        "chair",
        &[
            ("chair", "member"),
            ("member", "chair"),
            ("member", "member"),
        ],
        &[("chair", "member")],
        &[("member", 5)],
    ),
    (
        "advisor",
        "principal",
        &[("principal", "advisor"), ("advisor", "principal")],
        &[("principal", "advisor")],
        &[("advisor", 1)],
    ),
];

#[test]
fn each_shipped_score_is_the_designs_table() {
    assert_eq!(descant_score::SHIPPED.len(), TABLE.len());
    for (which, founder, messages, starts, limits) in TABLE {
        let score = shipped(which);
        assert_eq!(score.founder(), &name(founder), "{which}");
        assert_eq!(score.max_participants(), 8, "{which}");
        assert_eq!(pairs(&score, false), set(messages), "{which}: messages");
        assert_eq!(pairs(&score, true), set(starts), "{which}: starts");
        for (role, most) in limits {
            assert_eq!(
                score.role(&name(role)).unwrap().max_instances,
                *most,
                "{which}"
            );
        }
        // The founder's role holds the Human alone.
        assert_eq!(
            score.role(&name(founder)).unwrap().max_instances,
            1,
            "{which}"
        );
    }
}

#[test]
fn the_shipped_files_are_the_files_under_scores() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scores");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    on_disk.sort();
    let mut shipped: Vec<String> = descant_score::SHIPPED
        .iter()
        .map(|(n, _)| format!("{n}.toml"))
        .collect();
    shipped.sort();
    assert_eq!(on_disk, shipped);
}

/// `(score, role, rights, isolation, require_verification)` for every role of every score.
type Rights<'a> = (&'a str, &'a str, &'a [Right], Isolation, bool);

const RIGHTS: [Rights<'static>; 12] = [
    ("slp", "supervisor", &[], Isolation::None, false),
    (
        "slp",
        "lead",
        &[
            Right::Create,
            Right::Dispatch,
            Right::Answer,
            Right::Decide,
            Right::Verify,
        ],
        Isolation::None,
        false,
    ),
    ("slp", "peer", &[Right::Write], Isolation::Worktree, false),
    (
        "lead-reviewer",
        "lead",
        &[Right::Create, Right::Dispatch, Right::Answer],
        Isolation::None,
        false,
    ),
    (
        "lead-reviewer",
        "peer",
        &[Right::Write],
        Isolation::Worktree,
        false,
    ),
    (
        "lead-reviewer",
        "reviewer",
        &[Right::Decide, Right::Verify],
        Isolation::None,
        true,
    ),
    ("lead-peer", "lead", &[], Isolation::None, false),
    ("lead-peer", "peer", &[], Isolation::None, false),
    ("council", "chair", &[], Isolation::None, false),
    ("council", "member", &[], Isolation::None, false),
    ("advisor", "principal", &[], Isolation::None, false),
    ("advisor", "advisor", &[], Isolation::None, false),
];

#[test]
fn ac_014_each_shipped_role_has_the_rights_of_the_brief() {
    for (which, role, rights, isolation, require) in RIGHTS {
        let score = shipped(which);
        let declared = score.role(&name(role)).unwrap();
        let want: BTreeSet<Right> = rights.iter().copied().collect();
        assert_eq!(declared.work, want, "{which}/{role}");
        assert_eq!(declared.isolation, isolation, "{which}/{role}");
        assert_eq!(declared.require_verification, require, "{which}/{role}");
    }
    let listed: BTreeSet<(&str, &str)> = RIGHTS.iter().map(|(s, r, ..)| (*s, *r)).collect();
    for (which, _) in descant_score::SHIPPED {
        for role in shipped(which).roles().keys() {
            assert!(
                listed.contains(&(which, role.as_str())),
                "{which}/{role} is not in the table"
            );
        }
    }
}

#[test]
fn only_slp_and_lead_reviewer_have_work_rules_and_they_write_at_most_three_at_once() {
    for (which, _) in descant_score::SHIPPED {
        let score = shipped(which);
        let working = matches!(which, "slp" | "lead-reviewer");
        assert_eq!(score.has_work_rules(), working, "{which}");
        assert_eq!(score.max_writers(), DEFAULT_MAX_WRITERS, "{which}");
    }
}

#[test]
fn the_notice_routes_of_shipped_scores_are_mail_routes_too() {
    for (which, _) in descant_score::SHIPPED {
        assert_eq!(
            descant_score::notes(&shipped(which)),
            Vec::<String>::new(),
            "{which}"
        );
    }
}

#[test]
fn a_phase_1_score_reads_as_before() {
    let score = shipped("lead-peer");
    assert!(!score.has_work_rules());
    for role in score.roles().values() {
        assert!(role.work.is_empty());
        assert!(!role.require_verification);
        assert_eq!(role.isolation, Isolation::None);
    }
}

#[test]
fn a_score_whose_writers_may_not_message_the_lead_has_a_note() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/notice-routes.toml");
    let text = std::fs::read_to_string(path).unwrap();
    let score = descant_score::check(&text).unwrap();
    assert_eq!(
        descant_score::notes(&score),
        [
            "work notices go from `lead` to `peer`, which `may_message` does not allow for mail",
            "work notices go from `peer` to `lead`, which `may_message` does not allow for mail",
        ]
    );
}
