//! The four shipped scores check clean and say what the design's table says (FEAT-002 design,
//! "Shipped scores").

use std::collections::BTreeSet;

use descant_domain::score::{RoleName, Score};

fn name(text: &str) -> RoleName {
    RoleName::new(text).unwrap()
}

fn shipped(which: &str) -> Score {
    let (_, text) = descant_score::SHIPPED
        .iter()
        .find(|(n, _)| *n == which)
        .unwrap();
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

const TABLE: [Row<'static>; 4] = [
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
