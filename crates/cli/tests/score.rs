//! `descant score check` as a score author meets it (AC-008).

use std::path::Path;
use std::process::Command;

fn check(files: &[&Path]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_descant"))
        .arg("score")
        .arg("check")
        .args(files)
        .env_remove("DESCANT_STATE_DIR")
        .env_remove("HOME")
        .output()
        .unwrap();
    (out.status.success(), String::from_utf8(out.stdout).unwrap())
}

fn repo(path: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

#[test]
fn the_shipped_scores_check_clean() {
    let files: Vec<_> = ["slp", "lead-peer", "council", "advisor"]
        .iter()
        .map(|n| repo(&format!("scores/{n}.toml")))
        .collect();
    let refs: Vec<&Path> = files.iter().map(AsRef::as_ref).collect();
    let (ok, said) = check(&refs);
    assert!(ok, "{said}");
    assert_eq!(said.matches(": ok (").count(), 4, "{said}");
}

#[test]
fn every_finding_is_printed_with_its_file_and_line_and_the_command_fails() {
    let file = repo("crates/score/tests/fixtures/ac-008.toml");
    let (ok, said) = check(&[&file]);
    assert!(!ok);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 3, "{said}");
    let shown = file.display().to_string();
    assert!(
        lines[0].starts_with(&format!("{shown}:3:1: unknown key `colour`")),
        "{said}"
    );
    assert!(lines[1].starts_with(&format!("{shown}:6:24:")), "{said}");
    assert!(lines[2].starts_with(&format!("{shown}:12:")), "{said}");
}
