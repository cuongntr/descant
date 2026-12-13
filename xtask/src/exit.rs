//! `cargo xtask exit`: the exit suite of FEAT-002 (WP-016), FEAT-003 (WP-014) and FEAT-004
//! (WP-017). Every acceptance criterion of the three briefs a script can drive, the real agents
//! included, run together on one tree, with what each showed written to
//! `docs/research/exit-suite-feat-004-<date>.md`.
//!
//! It runs `verify` first, with the real agents' settings removed so no real test runs twice,
//! then every test target of the workspace once more with them set, one result per target, and
//! maps each criterion to the targets that prove it. Then it builds this machine's release archive
//! and the installer with `dist build` and installs them on a clean Linux container, which checks setup's text from the
//! installed binary (FEAT-003 AC-008). Last, state written by the Phase 1 release's own binary is
//! migrated by this tree's (`upgrade.rs`, FEAT-004 AC-019). FEAT-002's AC-020, installing a
//! release on clean machines of each platform, is run by the release workflow on a tag and
//! recorded beside this run.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

/// The settings that let the tests against the real agents run (see their test files).
const REAL: [&str; 3] = [
    "DESCANT_REAL_CLAUDE_TOKEN_FILE",
    "DESCANT_REAL_CODEX_HOME",
    "DESCANT_REAL_PI_AGENT_DIR",
];

/// The record's name, before its date.
const RECORD: &str = "exit-suite-feat-004";

/// How many times a failed test against a real agent runs again, at most: the providers' capacity
/// fails a run for minutes at a time (FEAT-004's RISK-101).
const RERUNS: u32 = 3;

/// The clean container the release is installed on.
const CLEAN_IMAGE: &str = "ubuntu:24.04";

/// Each criterion of FEAT-002's brief and the test targets that prove it: `<package>/<target>`,
/// as in the lines `cargo test` prints (`tests/<target>.rs`, or `src/lib.rs` for unit tests).
const FEAT_002: &[(&str, &[&str])] = &[
    (
        "AC-001",
        &["daemon/workers", "daemon/restart", "store/crash"],
    ),
    ("AC-002", &["daemon/real_journeys"]),
    (
        "AC-003",
        &[
            "daemon/workers",
            "cli/health",
            "daemon/real_claude_code",
            "daemon/real_codex",
            "daemon/real_pi",
        ],
    ),
    ("AC-004", &["cli/health", "daemon/health", "daemon/workers"]),
    (
        "AC-005",
        &[
            "protocol/tools",
            "mcp/serve",
            "daemon/real_claude_code",
            "daemon/real_codex",
            "daemon/real_pi",
        ],
    ),
    (
        "AC-006",
        &[
            "cli/mcp",
            "cli/teams",
            "daemon/real_claude_code",
            "daemon/real_codex",
            "daemon/real_pi",
        ],
    ),
    ("AC-007", &["daemon/enforcement", "cli/teams"]),
    ("AC-008", &["score/findings", "cli/score"]),
    ("AC-009", &["store/send", "daemon/workers"]),
    ("AC-010", &["daemon/workers"]),
    ("AC-011", &["daemon/workers"]),
    ("AC-012", &["daemon/status"]),
    ("AC-013", &["xtask offline (in verify)"]),
    ("AC-014", &["cli/teams", "daemon/status", "tui/draw"]),
    ("AC-015", &["daemon/status", "store/teams", "tui/draw"]),
    ("AC-016", &["cli/teams", "cli/daemon", "daemon/restart"]),
    (
        "AC-017",
        &["store/upgrade", "daemon/upgrade", "cli/upgrade"],
    ),
    ("AC-018", &["cli/daemon", "cli/mcp"]),
    (
        "AC-019",
        &["daemon/workers", "daemon/real_codex", "daemon/real_pi"],
    ),
    ("AC-021", &["daemon/status"]),
    ("AC-022", &["daemon/real_journeys"]),
    ("AC-023", &["daemon/real_journeys", "cli/score"]),
    (
        "AC-024",
        &[
            "daemon/real_claude_code",
            "daemon/real_codex",
            "daemon/real_pi",
        ],
    ),
    (
        "AC-025",
        &[
            "daemon/real_claude_code",
            "daemon/real_codex",
            "daemon/real_pi",
        ],
    ),
];

/// Each criterion of FEAT-003's brief but AC-006, which CHG-001 moved to Phase 3, and the test
/// targets that prove it, as for [`FEAT_002`]; `release` is the install check on a clean
/// container. The pi extension's own tests run in `verify`.
const FEAT_003: &[(&str, &[&str])] = &[
    ("AC-001", &["cli/real_attended_claude_code"]),
    ("AC-002", &["cli/real_attended"]),
    ("AC-003", &["cli/setup"]),
    (
        "AC-004",
        &[
            "cli/hooks",
            "cli/real_attended_claude_code",
            "cli/real_attended",
        ],
    ),
    (
        "AC-005",
        &[
            "cli/hooks",
            "cli/real_attended_claude_code",
            "cli/real_attended",
        ],
    ),
    ("AC-007", &["daemon/sessions", "cli/attended_mcp"]),
    ("AC-008", &["cli/setup", "release"]),
    ("AC-009", &["cli/hooks", "cli/real_attended"]),
    ("AC-010", &["cli/real_attended"]),
    ("AC-011", &["cli/health"]),
    ("AC-012", &["cli/setup"]),
];

/// Each criterion of FEAT-004's brief and the test targets that prove it, as for [`FEAT_002`];
/// `upgrade-check` is the Phase 1 release's state migrated ([`crate::upgrade`]). The pi
/// extension's own tests, which prove the pi part of AC-001 and AC-020, run in `verify`; so does
/// `xtask offline`, which runs the delegate journey with stand-ins and no network.
const FEAT_004: &[(&str, &[&str])] = &[
    (
        "AC-001",
        &[
            "score/findings",
            "daemon/work",
            "protocol/tools",
            "cli/attended_mcp",
            "daemon/sessions",
        ],
    ),
    ("AC-002", &["domain/assignment", "daemon/work", "cli/work"]),
    (
        "AC-003",
        &["store/work", "daemon/work", "daemon/verification"],
    ),
    ("AC-004", &["daemon/work"]),
    ("AC-005", &["daemon/verification", "cli/work"]),
    ("AC-006", &["daemon/work"]),
    ("AC-007", &["daemon/verification"]),
    ("AC-008", &["daemon/work"]),
    ("AC-009", &["daemon/work", "daemon/real_journeys"]),
    ("AC-010", &["cli/work", "cli/setup", "cli/unit", "tui/draw"]),
    ("AC-011", &["daemon/work"]),
    ("AC-012", &["daemon/work"]),
    ("AC-013", &["domain/assignment", "daemon/work"]),
    (
        "AC-014",
        &[
            "score/shipped",
            "score/work_rights",
            "domain/assignment",
            "daemon/work",
        ],
    ),
    (
        "AC-015",
        &[
            "daemon/real_journeys",
            "daemon/journeys",
            "xtask offline (in verify)",
        ],
    ),
    ("AC-016", &["daemon/real_journeys"]),
    ("AC-017", &["daemon/work", "daemon/verification"]),
    (
        "AC-018",
        &["daemon/work_scale", "store/work", "tui/draw", "cli/unit"],
    ),
    (
        "AC-019",
        &[
            "store/upgrade",
            "daemon/upgrade",
            "cli/upgrade",
            "upgrade-check",
        ],
    ),
    (
        "AC-020",
        &[
            "daemon/workers",
            "score/team_text",
            "daemon/sessions",
            "mcp/serve",
            "daemon/real_claude_code",
            "daemon/real_codex",
            "daemon/real_pi",
        ],
    ),
    (
        "AC-021",
        &[
            "score/findings",
            "score/shipped",
            "client/prompts",
            "cli/score",
            "daemon/enforcement",
            "daemon/health",
        ],
    ),
    (
        "AC-022",
        &[
            "daemon/enforcement",
            "store/send",
            "agents/claude_code",
            "tui/draw",
        ],
    ),
    (
        "AC-023",
        &[
            "daemon/workers",
            "store/hold",
            "daemon/real_claude_code",
            "daemon/real_codex",
            "daemon/real_pi",
        ],
    ),
    (
        "AC-024",
        &[
            "daemon/workers",
            "agents/claude_code",
            "agents/codex",
            "agents/pi",
        ],
    ),
    (
        "AC-025",
        &["domain/assignment", "store/work", "daemon/work"],
    ),
];

/// What one test target showed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Outcome {
    passed: u32,
    failed: u32,
    ignored: u32,
}

/// What the suite ran: each step's success and what it printed, and each target's result.
struct Ran {
    verify: (bool, String),
    tests: (bool, String),
    outcomes: BTreeMap<String, Outcome>,
    reruns: Vec<Rerun>,
    release: (bool, String),
    upgrade: (bool, String),
}

impl Ran {
    fn passed(&self) -> bool {
        self.verify.0
            && self.tests.0
            && self.release.0
            && self.upgrade.0
            && self.outcomes.values().all(|o| o.failed == 0)
    }
}

/// Runs the suite and writes its record; fails when anything failed, after writing it.
pub fn exit(root: &Path, target: &Path) -> Result<(), String> {
    let missing: Vec<&str> = REAL
        .iter()
        .copied()
        .filter(|name| std::env::var_os(name).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "the exit suite runs the real agents: set {} (see the real_*.rs tests)",
            missing.join(", ")
        ));
    }
    eprintln!("xtask exit: verify, without the real agents");
    let mut verify = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    verify.arg("verify");
    for name in REAL {
        verify.env_remove(name);
    }
    let verify = run_merged(verify, root)?;
    // One package at a time: `cargo test` names an integration test by its path within its
    // package only.
    let mut tests = (true, String::new());
    let mut outcomes = BTreeMap::new();
    let mut reruns = Vec::new();
    for package in packages(root)? {
        eprintln!("xtask exit: the tests of {package}, the real agents included");
        let mut command = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        command.args(["test", "-p", &package, "--no-fail-fast"]);
        let (passed, text) = run_merged(command, root)?;
        let mut read = self::outcomes(&short(&package), &text);
        for failure in failed_real_tests(&text) {
            eprintln!(
                "xtask exit: {} failed; again, up to {RERUNS} times",
                failure.test
            );
            let rerun = rerun(root, &package, &failure)?;
            if rerun.passed_again()
                && let Some(outcome) =
                    read.get_mut(&format!("{}/{}", short(&package), failure.target))
            {
                outcome.failed -= 1;
                outcome.passed += 1;
            }
            reruns.push(rerun);
        }
        // Passed once each failure that ran again passed; a build that failed reads nothing.
        tests.0 &= passed || (!read.is_empty() && read.values().all(|o| o.failed == 0));
        tests.1.push_str(&text);
        outcomes.extend(read);
    }
    eprintln!("xtask exit: the release built with dist, installed on a clean {CLEAN_IMAGE}");
    let release = release(root)?;
    eprintln!(
        "xtask exit: state written by release {}, migrated",
        crate::upgrade::PHASE_1
    );
    let upgrade = crate::upgrade::upgrade_check(root, target)?;
    let log = root.join("target/exit-suite.log");
    let _ = std::fs::write(
        &log,
        format!("{}\n{}\n{}\n{}", verify.1, tests.1, release.1, upgrade.1),
    );
    let ran = Ran {
        verify,
        tests,
        outcomes,
        reruns,
        release,
        upgrade,
    };
    let record = record(root, &ran);
    let date = output(Command::new("date").arg("+%F"), root)?;
    // A record already written that day is kept: the run after it gets the next number.
    let file = (1..100)
        .map(|n| {
            let suffix = if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            };
            root.join(format!("docs/research/{RECORD}-{}{suffix}.md", date.trim()))
        })
        .find(|file| !file.exists())
        .expect("a free name");
    std::fs::write(&file, record).map_err(|e| format!("writing {}: {e}", file.display()))?;
    eprintln!("xtask exit: recorded in {}", file.display());
    if !ran.passed() {
        return Err("the exit suite failed; the record says where".into());
    }
    Ok(())
}

/// Builds the release archive of this machine's target and the installer with `dist build`, as
/// the release workflow does, and installs them on a clean container of the machine's own
/// architecture with `tools/install-check-container.sh`, which checks setup's text from the
/// installed binary; whether both passed, and what they printed. The other targets are left to
/// the release workflow: `dist` builds none for macOS from Linux.
fn release(root: &Path) -> Result<(bool, String), String> {
    let host = host_target()?;
    let mut dist = Command::new("dist");
    dist.args(["build", "--artifacts=all", "--target", &host]);
    let (built, mut text) = match run_merged(dist, root) {
        Ok(ran) => ran,
        Err(e) => (
            false,
            format!("`dist build` could not run ({e}): install cargo-dist 0.34.0\n"),
        ),
    };
    if built {
        let mut check = Command::new("sh");
        check.args([
            "tools/install-check-container.sh",
            CLEAN_IMAGE,
            "target/distrib",
        ]);
        let (installed, said) = run_merged(check, root)?;
        text.push_str(&said);
        return Ok((installed, text));
    }
    Ok((false, text))
}

/// A test against a real agent that failed: its target, its name and why, as it said.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    target: String,
    test: String,
    why: String,
}

/// The target triple of this machine, as `rustc -vV` names it.
pub fn host_target() -> Result<String, String> {
    let out = Command::new("rustc")
        .arg("-vV")
        .output()
        .map_err(|e| format!("rustc -vV: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| "rustc -vV names no host".to_owned())
}

/// A failed test against a real agent, run again until it passes, [`RERUNS`] times at most: the
/// agents' answers vary from run to run and their providers fail for minutes at a time, so one
/// that fails is asked again, and the record keeps every run.
#[derive(Debug, Clone)]
struct Rerun {
    failure: Failure,
    attempts: Vec<Attempt>,
}

impl Rerun {
    fn passed_again(&self) -> bool {
        self.attempts.iter().any(|a| a.passed)
    }
}

/// One run again: whether it passed; else why, as it said, and whether its output shows the
/// agent's provider failing (at capacity or overloaded), which is recorded as such, not as passed.
#[derive(Debug, Clone)]
struct Attempt {
    passed: bool,
    why: String,
    provider: bool,
}

/// The tests of `real_*` targets that failed in a package's output, with the lines of their
/// panic.
fn failed_real_tests(text: &str) -> Vec<Failure> {
    let mut target = String::new();
    let mut failures = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Running tests/") {
            rest.split(".rs")
                .next()
                .unwrap_or(rest)
                .clone_into(&mut target);
        } else if let Some(test) = line
            .strip_prefix("test ")
            .and_then(|rest| rest.strip_suffix(" ... FAILED"))
            && target.starts_with("real_")
        {
            let why = text
                .lines()
                .skip_while(|l| !l.starts_with(&format!("thread '{test}'")))
                .take(2)
                .collect::<Vec<_>>()
                .join(" ");
            failures.push(Failure {
                target: target.clone(),
                test: test.to_owned(),
                why: why.chars().take(400).collect(),
            });
        }
    }
    failures
}

fn rerun(root: &Path, package: &str, failure: &Failure) -> Result<Rerun, String> {
    let mut attempts = Vec::new();
    while attempts.len() < RERUNS as usize && !attempts.iter().any(|a: &Attempt| a.passed) {
        let mut command = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        command.args([
            "test",
            "-p",
            package,
            "--test",
            &failure.target,
            "--",
            "--exact",
            &failure.test,
        ]);
        let (passed, text) = run_merged(command, root)?;
        attempts.push(attempt(&failure.test, passed, &text));
    }
    Ok(Rerun {
        failure: failure.clone(),
        attempts,
    })
}

/// What one run of `test` showed, from its output.
fn attempt(test: &str, passed: bool, output: &str) -> Attempt {
    let why = output
        .lines()
        .skip_while(|l| !l.starts_with(&format!("thread '{test}'")))
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(300)
        .collect();
    let lower = output.to_lowercase();
    let provider = !passed
        && ["at capacity", "overloaded", "provider failed"]
            .iter()
            .any(|sign| lower.contains(sign));
    Attempt {
        passed,
        why,
        provider,
    }
}

/// The workspace's packages, by name.
fn packages(root: &Path) -> Result<Vec<String>, String> {
    let metadata = output(
        Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())).args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
        ]),
        root,
    )?;
    let metadata: serde_json::Value =
        serde_json::from_str(&metadata).map_err(|e| format!("cargo metadata: {e}"))?;
    Ok(metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|package| package["name"].as_str().map(str::to_owned))
        .collect())
}

/// `descant-store` is `store`.
fn short(package: &str) -> String {
    package.trim_start_matches("descant-").to_owned()
}

/// Runs `command` in `root` with its error output in its output, as a person would read them,
/// echoing nothing; whether it succeeded, and what it printed.
fn run_merged(mut command: Command, root: &Path) -> Result<(bool, String), String> {
    let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut child = command
        .current_dir(root)
        .stdout(writer.try_clone().map_err(|e| e.to_string())?)
        .stderr(writer)
        .spawn()
        .map_err(|e| e.to_string())?;
    // The child's copies of the pipe must be its only writers, or reading never ends.
    drop(command);
    let mut text = String::new();
    std::io::Read::read_to_string(&mut { reader }, &mut text).map_err(|e| e.to_string())?;
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok((status.success(), text))
}

fn output(command: &mut Command, root: &Path) -> Result<String, String> {
    let out = command
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Each test target's result in `package`'s output, keyed `<package>/<target>`: a
/// `Running tests/<target>.rs (...)` line, `Running unittests ...` for the unit tests
/// (`<package>/unit`), or `Doc-tests ...` (`<package>/doc-tests`), then its `test result:`.
fn outcomes(package: &str, text: &str) -> BTreeMap<String, Outcome> {
    let mut all = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Running ") {
            current = Some(match rest.strip_prefix("tests/") {
                Some(file) => format!("{package}/{}", file.split(".rs").next().unwrap_or(file)),
                None => format!("{package}/unit"),
            });
        } else if line.starts_with("Doc-tests ") {
            current = Some(format!("{package}/doc-tests"));
        } else if let Some(result) = line.strip_prefix("test result: ")
            && let Some(name) = current.take()
        {
            // A package with a library and a binary has two unit targets: they add up.
            let entry: &mut Outcome = all.entry(name).or_default();
            let read = counts(result);
            entry.passed += read.passed;
            entry.failed += read.failed;
            entry.ignored += read.ignored;
        }
    }
    all
}

/// `ok. 5 passed; 0 failed; 1 ignored; ...`
fn counts(result: &str) -> Outcome {
    let number = |word: &str| -> u32 {
        result
            .split(';')
            .find_map(|part| {
                let part = part
                    .trim()
                    .trim_start_matches("ok. ")
                    .trim_start_matches("FAILED. ");
                part.strip_suffix(word)?.trim().parse().ok()
            })
            .unwrap_or(0)
    };
    Outcome {
        passed: number(" passed"),
        failed: number(" failed"),
        ignored: number(" ignored"),
    }
}

/// The record, in Markdown, with the frontmatter `docs/research/` asks for.
fn record(root: &Path, ran: &Ran) -> String {
    let Ran {
        verify,
        tests,
        outcomes,
        reruns,
        release,
        upgrade,
    } = ran;
    let git = |args: &[&str]| output(Command::new("git").args(args), root).unwrap_or_default();
    let commit = git(&["rev-parse", "--short", "HEAD"]);
    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let dirty = !git(&["status", "--porcelain", "--untracked-files=no"])
        .trim()
        .is_empty();
    let version = |program: &str| {
        output(Command::new(program).arg("--version"), root)
            .map_or_else(|e| format!("not found ({e})"), |v| v.trim().to_owned())
    };
    let date = output(Command::new("date").arg("+%F"), root).unwrap_or_default();
    let mut text = String::new();
    let _ = write!(
        text,
        "---\ntype: research\nstatus: active\nowner: Repository owner\nsummary: The exit suite \
         of FEAT-002, FEAT-003 and FEAT-004 on {date}: every criterion a script drives, with \
         the real agents, {verdict}.\n---\n\n# Exit suite — FEAT-002, FEAT-003 and FEAT-004\n\n\
         Written by `cargo xtask exit` (FEAT-002/WP-016, FEAT-003/WP-014, FEAT-004/WP-017). Run on {date} at \
         commit `{commit}`, tree `{tree}`{dirty}.\n\n\
         Agents: Claude Code `{claude}`, Codex `{codex}`, pi `{pi}`.\n\n\
         `cargo xtask verify`, without the real agents: **{verify_result}**.\n",
        date = date.trim(),
        verdict = if ran.passed() {
            "all passed"
        } else {
            "failures found"
        },
        commit = commit.trim(),
        tree = tree.trim(),
        dirty = if dirty {
            " (with changes not committed)"
        } else {
            ""
        },
        claude = version("claude"),
        codex = version("codex"),
        pi = version("pi"),
        verify_result = if verify.0 { "passed" } else { "failed" },
    );
    for line in verify.1.lines().filter(|l| l.starts_with("xtask offline:")) {
        let _ = writeln!(text, "\n> {line}");
    }
    criteria_section(&mut text, ran);
    release_section(&mut text, release);
    upgrade_section(&mut text, upgrade);
    text.push_str(
        "\n## Test targets\n\nWith the real agents' settings, all at once.\n\n\
         | Target | Passed | Failed | Ignored |\n|---|---|---|---|\n",
    );
    for (name, o) in outcomes {
        let _ = writeln!(
            text,
            "| {name} | {} | {} | {} |",
            o.passed, o.failed, o.ignored
        );
    }
    reruns_section(&mut text, reruns);
    let real: Vec<&str> = tests
        .1
        .lines()
        .filter(|l| l.starts_with("test real_") || l.starts_with("test a_real_"))
        .collect();
    if !real.is_empty() {
        text.push_str("\n## Tests against the real agents\n\n```\n");
        for line in real {
            let _ = writeln!(text, "{line}");
        }
        text.push_str("```\n");
    }
    // The record names no one's home: paths under the repository are written from it.
    match std::fs::canonicalize(root) {
        Ok(full) => text.replace(&format!("{}/", full.display()), ""),
        Err(_) => text,
    }
}

/// Each feature's criteria, each with the targets that prove it and their result.
fn criteria_section(text: &mut String, ran: &Ran) {
    let step = |passed: bool| if passed { "passed" } else { "FAILED" };
    let result_of = |target: &str| match ran.outcomes.get(target) {
        Some(o) if o.failed == 0 && o.passed > 0 => "passed",
        Some(o) if o.failed > 0 => "FAILED",
        Some(_) => "ran nothing",
        None if target.starts_with("xtask offline") => step(ran.verify.0),
        None if target == "release" => step(ran.release.0),
        None if target == "upgrade-check" => step(ran.upgrade.0),
        None => "not run",
    };
    for (feature, criteria) in [
        ("FEAT-002", FEAT_002),
        ("FEAT-003", FEAT_003),
        ("FEAT-004", FEAT_004),
    ] {
        let _ = write!(
            *text,
            "\n## Criteria of {feature}\n\n| Criterion | Proved by | Result |\n|---|---|---|\n"
        );
        for (criterion, targets) in criteria {
            let result = targets
                .iter()
                .map(|target| result_of(target))
                .fold("passed", |all, one| if one == "passed" { all } else { one });
            // Named with its feature: the features number their criteria alike.
            let _ = writeln!(
                *text,
                "| {feature}/{criterion} | {} | {result} |",
                targets.join(", ")
            );
        }
        if feature == "FEAT-002" {
            text.push_str(
                "| FEAT-002/AC-020 | the release workflow's install check, on a tag | recorded \
                 beside, when run |\n",
            );
        }
    }
}

/// What the install on a clean container said, its last lines.
fn release_section(text: &mut String, release: &(bool, String)) {
    let _ = write!(
        *text,
        "\n## The release on a clean container\n\n`dist build --target <this machine's>`, then \
         `tools/install-check-container.sh {CLEAN_IMAGE} target/distrib`: **{}**.\n\n```\n{}\n```\n",
        if release.0 { "passed" } else { "failed" },
        release
            .1
            .lines()
            .rev()
            .take(15)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// What the Phase 1 release's binary and this tree's did on one state, in full.
fn upgrade_section(text: &mut String, upgrade: &(bool, String)) {
    let _ = write!(
        *text,
        "\n## State written by release {phase_1}\n\n`cargo xtask upgrade-check`: release \
         {phase_1}'s archive for this machine, checked against its SHA-256, writes a team, a worker \
         and a mail; this tree's binary starts on it; then the release's binary is given the \
         upgraded database and, in its place, the backup: **{}**.\n\n```\n{}```\n",
        if upgrade.0 { "passed" } else { "failed" },
        upgrade.1,
        phase_1 = crate::upgrade::PHASE_1,
    );
}

/// The tests against the real agents that ran again, with why each failed first and what each
/// run again showed.
fn reruns_section(text: &mut String, reruns: &[Rerun]) {
    if reruns.is_empty() {
        return;
    }
    let _ = write!(
        *text,
        "\n## Run again\n\nA test against a real agent that failed was run again until it passed, \
         {RERUNS} times at most; the counts above take the last run. A run whose output shows the \
         agent's provider failing is marked so: it is not a pass.\n\n\
         | Test | First run | Runs again |\n|---|---|---|\n",
    );
    for rerun in reruns {
        let again: Vec<String> = rerun
            .attempts
            .iter()
            .enumerate()
            .map(|(n, a)| {
                let what = match (a.passed, a.provider) {
                    (true, _) => "passed".to_owned(),
                    (false, true) => format!("FAILED, the provider failing: {}", a.why),
                    (false, false) => format!("FAILED: {}", a.why),
                };
                format!("{}. {what}", n + 1)
            })
            .collect();
        let _ = writeln!(
            text,
            "| {}/{} | failed: {} | {} |",
            rerun.failure.target,
            rerun.failure.test,
            rerun.failure.why.replace('|', "\\|"),
            again.join("<br>").replace('|', "\\|"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_targets_result_is_read_from_cargos_output() {
        let text = "     Running unittests src/lib.rs (target/debug/deps/descant_daemon-1)\n\
                    test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured\n\
                    \x20    Running unittests src/main.rs (target/debug/deps/descant-1)\n\
                    test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured\n\
                    \x20    Running tests/teams.rs (target/debug/deps/teams-2)\n\
                    test result: FAILED. 7 passed; 1 failed; 2 ignored; 0 measured\n\
                    \x20    Running tests/real_pi.rs (target/debug/deps/real_pi-3)\n\
                    test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured\n\
                    \x20  Doc-tests descant_daemon\n\
                    test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured\n";
        let read = outcomes("daemon", text);
        let outcome = |passed, failed, ignored| Outcome {
            passed,
            failed,
            ignored,
        };
        assert_eq!(read.get("daemon/real_pi"), Some(&outcome(6, 0, 0)));
        assert_eq!(read.get("daemon/teams"), Some(&outcome(7, 1, 2)));
        assert_eq!(read.get("daemon/unit"), Some(&outcome(5, 0, 0)));
        assert_eq!(read.get("daemon/doc-tests"), Some(&outcome(0, 0, 0)));
        assert_eq!(read.len(), 4, "{read:?}");
    }

    #[test]
    fn every_criterion_but_those_run_elsewhere_has_targets() {
        let named = |criteria: &[(&str, &[&str])]| -> Vec<String> {
            criteria.iter().map(|(c, _)| (*c).to_owned()).collect()
        };
        let expected = |last: u32, but: u32| -> Vec<String> {
            (1..=last)
                .filter(|n| *n != but)
                .map(|n| format!("AC-{n:03}"))
                .collect()
        };
        assert_eq!(named(FEAT_002), expected(25, 20));
        assert_eq!(named(FEAT_003), expected(12, 6));
        assert_eq!(named(FEAT_004), expected(25, 0));
        for (criterion, targets) in FEAT_002.iter().chain(FEAT_003).chain(FEAT_004) {
            for target in *targets {
                // `<package>/unit` is a package's unit tests, in its sources.
                if let Some((package, file)) = target.split_once('/')
                    && file != "unit"
                {
                    let path = format!(
                        "{}/../crates/{package}/tests/{file}.rs",
                        env!("CARGO_MANIFEST_DIR")
                    );
                    assert!(Path::new(&path).exists(), "{criterion}: {path}");
                }
            }
        }
    }
}

#[cfg(test)]
mod rerun_tests {
    use super::*;

    #[test]
    fn a_failed_test_of_a_real_target_is_found_with_its_panic() {
        let text = "     Running tests/workers.rs (target/debug/deps/workers-1)\n\
                    test a_plain_one ... FAILED\n\
                    \x20    Running tests/real_pi.rs (target/debug/deps/real_pi-2)\n\
                    test a_real_pi_worker_x ... FAILED\n\
                    test a_real_pi_worker_y ... ok\n\
                    thread 'a_real_pi_worker_x' (7) panicked at crates/daemon/tests/real_pi.rs:9:5:\n\
                    no file\n";
        let failures = failed_real_tests(text);
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert_eq!(failures[0].target, "real_pi");
        assert_eq!(failures[0].test, "a_real_pi_worker_x");
        assert!(
            failures[0].why.contains("real_pi.rs:9:5: no file"),
            "{failures:?}"
        );
    }

    #[test]
    fn a_run_again_that_shows_the_provider_failing_is_marked_so_and_not_passed() {
        let text = "test a_real_codex_x ... FAILED\n\
                    thread 'a_real_codex_x' (7) panicked at crates/daemon/tests/real_codex.rs:9:5:\n\
                    mail 1 not acknowledged\n\
                    stderr: Selected model is at capacity. Please try a different model.\n";
        let failed = attempt("a_real_codex_x", false, text);
        assert!(!failed.passed && failed.provider, "{failed:?}");
        assert!(
            failed.why.contains("real_codex.rs:9:5: mail 1"),
            "{failed:?}"
        );
        let other = attempt(
            "a_real_codex_x",
            false,
            "thread 'a_real_codex_x' panicked\nno file\n",
        );
        assert!(!other.provider, "{other:?}");
        assert!(!attempt("a_real_codex_x", true, text).provider);
    }
}
