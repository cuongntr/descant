//! What `score check` reports: every finding at once, each at its line, with the valid
//! alternatives (AC-008).

use descant_domain::score::RoleName;
use descant_score::{Finding, MAX_CARD, PromptFiles, check, check_with, prompt_files};

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

fn findings(text: &str) -> Vec<Finding> {
    check(text).expect_err("findings")
}

fn lines(found: &[Finding]) -> Vec<usize> {
    found.iter().map(|f| f.line).collect()
}

#[test]
fn ac_008_three_findings_each_with_its_line_and_alternatives() {
    let found = findings(&fixture("ac-008.toml"));
    assert_eq!(lines(&found), [3, 6, 12], "{found:#?}");

    assert!(
        found[0].message.contains("unknown key `colour`"),
        "{}",
        found[0]
    );
    assert_eq!(
        found[0].alternatives,
        [
            "descant_score",
            "description",
            "founder",
            "limits",
            "roles",
            "prompt",
            "prompt_file"
        ]
    );

    assert!(found[1].message.contains("`reviewer`"), "{}", found[1]);
    assert_eq!(found[1].column, 24, "{}", found[1]);
    assert_eq!(found[1].alternatives, ["auditor", "lead", "peer"]);

    assert!(found[2].message.contains("role `auditor`"), "{}", found[2]);
    assert!(
        found[2].message.contains("no participant can ever hold"),
        "{}",
        found[2]
    );
    // Only roles that can exist could start it: lead, and peer, which lead starts.
    assert_eq!(
        found[2].alternatives,
        ["may_start of `lead`", "may_start of `peer`"]
    );
}

#[test]
fn ac_001_each_work_rule_problem_is_a_finding_at_its_line() {
    let found = findings(&fixture("work-rules.toml"));
    let said: Vec<String> = found.iter().map(ToString::to_string).collect();
    let expect = [
        "5:15: the team allows no writer: `max_writers` must be 1 or more",
        "7:2: the score has work rules, but no role may `answer`",
        "7:2: the score has work rules, but no role may `decide`",
        "9:31: role `lead` is the founder's, which the Human holds",
        "9:40: unknown right `merge` in the work of role `lead` (valid: create, dispatch, \
         answer, decide, verify, write)",
        "13:18: `write` is listed twice in `work`",
        "15:1: `stall` declares stall rules, which come in Phase 3",
        "18:24: role `checker` requires verification of its acceptances, but may not decide",
        "20:13: role `checker` has an isolation level, but may not write",
    ];
    assert_eq!(said.len(), expect.len(), "{said:#?}");
    for (got, want) in said.iter().zip(expect) {
        assert!(got.starts_with(want), "{got}\n  should start with\n{want}");
    }
}

#[test]
fn work_rules_outside_their_place_are_findings() {
    let text = r#"descant_score = 1
founder = "lead"
work = ["create"]

[limits]
max_writers = 2

[roles.lead]
work = "create"
isolation = "sandbox"
require_verification = "yes"
"#;
    let said: Vec<String> = findings(text).iter().map(ToString::to_string).collect();
    let expect = [
        "3:1: `work` belongs in each role, as the list of its rights, not in the score",
        "6:15: `max_writers` limits leases, and no role of this score has work rules",
        "9:8: `work` is a list of rights",
        "10:13: isolation `sandbox` comes in Phase 4 (valid: none, worktree)",
        "11:24: `require_verification` is `true` or `false`",
    ];
    assert_eq!(said.len(), expect.len(), "{said:#?}");
    for (got, want) in said.iter().zip(expect) {
        assert!(got.starts_with(want), "{got}\n  should start with\n{want}");
    }
}

#[test]
fn a_finding_reads_as_line_column_message_and_alternatives() {
    let found = findings(&fixture("ac-008.toml"));
    assert_eq!(
        found[1].to_string(),
        "6:24: role `lead` may message `reviewer`, which the score does not define \
         (valid: auditor, lead, peer)"
    );
}

#[test]
fn every_kind_of_finding_is_reported_at_once() {
    let text = r#"descant_score = 2
founder = "Boss"

[limits]
max_participants = 0
max_teams = 3

[roles.lead]
max_instances = "two"
permissions = "maybe"
isolation = "jail"
may_start = "peer"

[roles.Peer]

[roles.idle]
max_instances = 0
may_start = ["idle"]
"#;
    let found = findings(text);
    let said: Vec<String> = found.iter().map(ToString::to_string).collect();
    let expect = [
        "1:17: this Descant reads score format 1",
        "2:11: `Boss` is not a role name",
        "5:20: the team allows no participant",
        "6:1: unknown key `max_teams` in `limits` (valid: max_participants, max_writers)",
        "9:17: `max_instances` is a whole number",
        "10:15: unknown `permissions` for role `lead` (valid: refuse, allow)",
        "11:13: unknown `isolation` for role `lead` (valid: none, worktree)",
        "12:13: `may_start` is a list of role names",
        "14:8: `Peer` is not a role name",
        "17:17: role `idle` allows no instance",
    ];
    assert_eq!(said.len(), expect.len(), "{said:#?}");
    for (got, want) in said.iter().zip(expect) {
        assert!(got.starts_with(want), "{got}\n  should start with\n{want}");
    }
}

#[test]
fn a_file_that_is_not_toml_is_one_finding_at_its_line() {
    let found = findings("descant_score = 1\nfounder = \"lead\n");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].line, 2);
    assert!(
        found[0].message.starts_with("not valid TOML"),
        "{}",
        found[0]
    );
}

#[test]
fn missing_format_and_founder_are_findings_at_the_top() {
    let found = findings("[roles.lead]\n");
    let said: Vec<String> = found.iter().map(ToString::to_string).collect();
    assert_eq!(found.len(), 2, "{said:#?}");
    assert!(said.iter().all(|f| f.starts_with("1:1:")), "{said:#?}");
    assert!(said[0].contains("descant_score = 1"), "{said:#?}");
    assert!(said[1].contains("founder"), "{said:#?}");
}

#[test]
fn an_undefined_founder_names_the_roles() {
    let found = findings("descant_score = 1\nfounder = \"boss\"\n[roles.lead]\n");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!((found[0].line, found[0].column), (2, 11));
    assert_eq!(found[0].alternatives, ["lead"]);
}

#[test]
fn a_role_started_only_by_an_unreachable_role_is_unreachable_too() {
    let found = findings(&fixture("unreachable-chain.toml"));
    assert_eq!(lines(&found), [7, 10], "{found:#?}");
    assert!(found[0].message.contains("role `peer`"), "{}", found[0]);
    assert!(found[1].message.contains("role `helper`"), "{}", found[1]);
    // Neither peer nor helper can exist, so only lead could start them.
    assert_eq!(found[1].alternatives, ["may_start of `lead`"]);
}

#[test]
fn a_name_listed_twice_is_reported_at_each_place() {
    let text = "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\nmay_message = [\"ghost\", \"ghost\"]\n";
    let said: Vec<String> = findings(text).iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 2, "{said:#?}");
    assert!(
        said[0].starts_with("4:16: role `lead` may message `ghost`, which"),
        "{said:#?}"
    );
    assert!(
        said[1].starts_with("4:25: `ghost` is listed twice in `may_message`"),
        "{said:#?}"
    );
}

#[test]
fn a_badly_named_role_is_still_read_for_its_own_findings() {
    let text = "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\n[roles.\"Bad\"]\nbogus = 1\n";
    let said: Vec<String> = findings(text).iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 2, "{said:#?}");
    assert!(
        said[0].starts_with("4:8: `Bad` is not a role name"),
        "{said:#?}"
    );
    assert!(
        said[1].starts_with("5:1: unknown key `bogus` in role `Bad`"),
        "{said:#?}"
    );
}

#[test]
fn a_description_must_be_text() {
    let text = "descant_score = 1\ndescription = { work = 1 }\nfounder = \"lead\"\n[roles.lead]\n";
    let said: Vec<String> = findings(text).iter().map(ToString::to_string).collect();
    assert_eq!(
        said,
        ["2:15: `description` is text, in quotes"],
        "{said:#?}"
    );
}

#[test]
fn a_badly_named_role_with_no_instance_has_both_findings() {
    let text =
        "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\n[roles.\"Bad\"]\nmax_instances = 0\n";
    let said: Vec<String> = findings(text).iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 2, "{said:#?}");
    assert!(
        said[0].starts_with("4:8: `Bad` is not a role name"),
        "{said:#?}"
    );
    assert!(
        said[1].starts_with("5:17: role `Bad` allows no instance"),
        "{said:#?}"
    );
}

#[test]
fn the_participant_limit_decides_which_roles_can_exist() {
    let text = "descant_score = 1\nfounder = \"lead\"\n[limits]\nmax_participants = 1\n[roles.lead]\nmay_start = [\"peer\"]\n[roles.peer]\n";
    let found = findings(text);
    assert_eq!(found.len(), 1, "{found:#?}");
    let said = found[0].to_string();
    assert!(
        said.starts_with("7:8: role `peer` takes 1 starts from the founder, so 2 places"),
        "{said}"
    );
    assert_eq!(
        found[0].alternatives,
        ["`max_participants = 2` or more, in `[limits]`"]
    );
}

#[test]
fn a_missing_route_and_a_route_beyond_the_limit_are_told_apart() {
    let text = "descant_score = 1\nfounder = \"a\"\n[limits]\nmax_participants = 2\n[roles.a]\nmay_start = [\"b\"]\n[roles.b]\nmay_start = [\"c\"]\n[roles.c]\n[roles.lost]\n";
    let found = findings(text);
    let said: Vec<String> = found.iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 2, "{said:#?}");
    // c has a route but needs a third place: the limit is the fix.
    assert!(
        said[0].starts_with("9:8: role `c` takes 2 starts from the founder, so 3 places"),
        "{said:#?}"
    );
    assert_eq!(
        found[0].alternatives,
        ["`max_participants = 3` or more, in `[limits]`"]
    );
    // lost has no route at all: a route is the fix, from any role a chain reaches.
    assert!(
        said[1].starts_with("10:8: no participant can ever hold role `lost`"),
        "{said:#?}"
    );
    assert_eq!(
        found[1].alternatives,
        [
            "may_start of `a`",
            "may_start of `b` with `max_participants = 3` or more",
            "may_start of `c` with `max_participants = 4` or more",
        ]
    );
}

#[test]
fn a_founder_role_with_no_instance_still_has_its_routes_judged() {
    let text = "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\nmax_instances = 0\nmay_start = [\"peer\"]\n[roles.peer]\n[roles.lost]\n";
    let said: Vec<String> = findings(text).iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 2, "{said:#?}");
    assert!(
        said[0].starts_with("4:17: role `lead` allows no instance"),
        "{said:#?}"
    );
    assert!(
        said[1].starts_with("7:8: no participant can ever hold role `lost`"),
        "{said:#?}"
    );
}

#[test]
fn a_badly_named_roles_routes_are_checked_too() {
    let text = "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\n[roles.\"Bad\"]\nmay_message = [\"ghost\", \"lead\"]\n";
    let said: Vec<String> = findings(text).iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 2, "{said:#?}");
    assert!(
        said[0].starts_with("4:8: `Bad` is not a role name"),
        "{said:#?}"
    );
    assert_eq!(
        said[1],
        "5:16: role `Bad` may message `ghost`, which the score does not define (valid: lead)"
    );
}

#[test]
fn advice_names_the_founders_own_count_when_that_is_also_needed() {
    let text = "descant_score = 1\nfounder = \"a\"\n[limits]\nmax_participants = 1\n[roles.a]\nmax_instances = 0\n[roles.b]\n";
    let found = findings(text);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[1].message.contains("role `b`"), "{}", found[1]);
    assert_eq!(
        found[1].alternatives,
        ["may_start of `a` with `max_participants = 2` or more once `a` allows an instance"]
    );
}

/// A score with cards, each line numbered in the comment beside it.
const CARDS: &str = r#"descant_score = 1
founder = "lead"
prompt = "common"
prompt_file = "team.md"

[roles.lead]
may_start = ["peer"]
description = "two\nlines"
prompt_file = "../lead.md"

[roles.peer]
description = "DESCRIPTION"
prompt_file = "peer.md"

[roles.other]
max_instances = 0
prompt_file = "gone.md"
"#;

#[test]
fn ac_021_each_card_finding_is_at_its_line() {
    let text = CARDS.replace("DESCRIPTION", &"d".repeat(121));
    let mut files = PromptFiles::new();
    files.insert(
        "peer.md".into(),
        Err("it is a symbolic link, which is not followed".into()),
    );
    let found = check_with(&text, &files).expect_err("findings");
    let said: Vec<String> = found
        .iter()
        .filter(|f| !f.message.contains("no participant") && !f.message.contains("instance"))
        .map(|f| format!("{}: {}", f.line, f.message))
        .collect();
    assert_eq!(
        said,
        [
            "4: the score has both `prompt` and `prompt_file`: keep one",
            "8: the `description` of role `lead` is one line",
            "9: prompt file `../lead.md` of role `lead` is not inside the score's directory: \
             give a relative path with no `.` or `..`",
            "12: the `description` of role `peer` has 121 characters, more than 120",
            "13: prompt file `peer.md` of role `peer`: it is a symbolic link, which is not \
             followed",
            "17: prompt file `gone.md` of role `other` was not read with the score",
        ],
        "{found:#?}"
    );
    assert_eq!(prompt_files(&text), ["team.md", "peer.md", "gone.md"]);
}

#[test]
fn ac_021_a_card_over_16_kib_is_a_finding_at_its_role() {
    let text = "descant_score = 1\nfounder = \"lead\"\nprompt_file = \"common.md\"\n\n\
                [roles.lead]\nmay_start = [\"peer\"]\nprompt_file = \"lead.md\"\n\n\
                [roles.peer]\nprompt = \"short\"\n";
    let mut files = PromptFiles::new();
    files.insert("common.md".into(), Ok("c".repeat(MAX_CARD - 5)));
    files.insert("lead.md".into(), Ok("l".repeat(6)));
    let found = check_with(text, &files).expect_err("findings");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].line, 7);
    assert!(found[0].message.contains("role `lead`"), "{}", found[0]);
    // At the limit exactly, it checks, with its texts.
    files.insert("lead.md".into(), Ok("l".repeat(5)));
    let checked = check_with(text, &files).unwrap();
    assert_eq!(
        checked.cards.common.as_deref().map(str::len),
        Some(MAX_CARD - 5)
    );
    let lead = &checked.cards.roles[&RoleName::new("lead").unwrap()];
    assert_eq!(
        (lead.description.as_deref(), lead.prompt.as_deref()),
        (None, Some("lllll"))
    );
    // A common text alone over the limit is a finding at its own key.
    files.insert("common.md".into(), Ok("c".repeat(MAX_CARD + 1)));
    let found = check_with(text, &files).expect_err("findings");
    assert_eq!(lines(&found), [3], "{found:#?}");
}
