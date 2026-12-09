//! `cargo xtask exit`: FEAT-002's exit suite (WP-016). Every acceptance criterion of the brief a
//! script can drive, the real agents included, run together on one tree, with what each showed
//! written to `docs/research/exit-suite-feat-002-<date>.md`.
//!
//! It runs `verify` first, with the real agents' settings removed so no real test runs twice,
//! then every test target of the workspace once more with them set, one result per target, and
//! maps each criterion to the targets that prove it. AC-020, installing a release on clean
//! machines, is run by the release workflow on a tag and recorded beside this run.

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

/// Each criterion and the test targets that prove it: `<package>/<target>`, as in the lines
/// `cargo test` prints (`tests/<target>.rs`, or `src/lib.rs` for unit tests).
const CRITERIA: &[(&str, &[&str])] = &[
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

/// What one test target showed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Outcome {
    passed: u32,
    failed: u32,
    ignored: u32,
}

/// Runs the suite and writes its record; fails when anything failed, after writing it.
pub fn exit(root: &Path) -> Result<(), String> {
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
            eprintln!("xtask exit: {} failed; once more", failure.test);
            let rerun = rerun(root, &package, &failure)?;
            if rerun.passed_again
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
    let log = root.join("target/exit-suite.log");
    let _ = std::fs::write(&log, format!("{}\n{}", verify.1, tests.1));
    let record = record(root, &verify, &tests, &outcomes, &reruns);
    let date = output(Command::new("date").arg("+%F"), root)?;
    // A record already written that day is kept: the run after it gets the next number.
    let file = (1..100)
        .map(|n| {
            let suffix = if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            };
            root.join(format!(
                "docs/research/exit-suite-feat-002-{}{suffix}.md",
                date.trim()
            ))
        })
        .find(|file| !file.exists())
        .expect("a free name");
    std::fs::write(&file, record).map_err(|e| format!("writing {}: {e}", file.display()))?;
    eprintln!("xtask exit: recorded in {}", file.display());
    let failed = !verify.0 || !tests.0 || outcomes.values().any(|o| o.failed > 0);
    if failed {
        return Err("the exit suite failed; the record says where".into());
    }
    Ok(())
}

/// A test against a real agent that failed: its target, its name and why, as it said.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    target: String,
    test: String,
    why: String,
}

/// A failed test against a real agent, run once more: the agents' answers vary from run to run,
/// so one that fails is asked again, and the record keeps both.
#[derive(Debug, Clone)]
struct Rerun {
    failure: Failure,
    passed_again: bool,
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
    let (passed_again, _) = run_merged(command, root)?;
    Ok(Rerun {
        failure: failure.clone(),
        passed_again,
    })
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
fn record(
    root: &Path,
    verify: &(bool, String),
    tests: &(bool, String),
    outcomes: &BTreeMap<String, Outcome>,
    reruns: &[Rerun],
) -> String {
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
    let all_passed = verify.0 && tests.0 && outcomes.values().all(|o| o.failed == 0);
    let _ = write!(
        text,
        "---\ntype: research\nstatus: active\nowner: Repository owner\nsummary: FEAT-002's exit \
         suite on {date}: every criterion a script drives, with the real agents, {verdict}.\n\
         ---\n\n# Exit suite — FEAT-002\n\n\
         Written by `cargo xtask exit` (FEAT-002/WP-016). Run on {date} at commit `{commit}`, tree \
         `{tree}`{dirty}.\n\n\
         Agents: Claude Code `{claude}`, Codex `{codex}`, pi `{pi}`.\n\n\
         `cargo xtask verify`, without the real agents: **{verify_result}**.\n",
        date = date.trim(),
        verdict = if all_passed {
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
    text.push_str("\n## Criteria\n\n| Criterion | Proved by | Result |\n|---|---|---|\n");
    for (criterion, targets) in CRITERIA {
        let result = targets
            .iter()
            .map(|target| match outcomes.get(*target) {
                Some(o) if o.failed == 0 && o.passed > 0 => "passed",
                Some(o) if o.failed > 0 => "FAILED",
                Some(_) => "ran nothing",
                None if target.starts_with("xtask offline") => {
                    if verify.0 {
                        "passed"
                    } else {
                        "FAILED"
                    }
                }
                None => "not run",
            })
            .fold("passed", |all, one| if one == "passed" { all } else { one });
        let _ = writeln!(text, "| {criterion} | {} | {result} |", targets.join(", "));
    }
    text.push_str(
        "| AC-020 | the release workflow's install check, on a tag | recorded below, when run |\n",
    );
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
    text
}

/// The tests against the real agents that ran twice, with why each failed first.
fn reruns_section(text: &mut String, reruns: &[Rerun]) {
    if reruns.is_empty() {
        return;
    }
    {
        text.push_str(
            "\n## Run once more\n\nA test against a real agent that failed was run once more; \
             the counts above take the second run.\n\n| Test | First run | Second run |\n|---|---|---|\n",
        );
        for rerun in reruns {
            let _ = writeln!(
                text,
                "| {}/{} | failed: {} | {} |",
                rerun.failure.target,
                rerun.failure.test,
                rerun.failure.why.replace('|', "\\|"),
                if rerun.passed_again {
                    "passed"
                } else {
                    "FAILED"
                }
            );
        }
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
    fn every_criterion_but_ac_020_has_targets() {
        let named: Vec<&str> = CRITERIA.iter().map(|(c, _)| *c).collect();
        let expected: Vec<String> = (1..=25)
            .filter(|n| *n != 20)
            .map(|n| format!("AC-{n:03}"))
            .collect();
        assert_eq!(named, expected);
        for (criterion, targets) in CRITERIA {
            for target in *targets {
                if let Some((package, file)) = target.split_once('/') {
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
}
