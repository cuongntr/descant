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
    let files: Vec<_> = descant_score::SHIPPED
        .iter()
        .map(|(n, _)| repo(&format!("scores/{n}.toml")))
        .collect();
    let refs: Vec<&Path> = files.iter().map(AsRef::as_ref).collect();
    let (ok, said) = check(&refs);
    assert!(ok, "{said}");
    assert_eq!(
        said.matches(": ok (").count(),
        descant_score::SHIPPED.len(),
        "{said}"
    );
    assert!(
        said.contains(
            "slp.toml: ok (3 roles; the founder takes `supervisor`; work rules, up to 3 writers)"
        ),
        "{said}"
    );
    assert!(!said.contains("note:"), "{said}");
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

#[test]
fn a_clean_score_whose_notices_travel_beyond_its_mail_routes_is_noted() {
    let file = repo("crates/score/tests/fixtures/notice-routes.toml");
    let (ok, said) = check(&[&file]);
    assert!(ok, "{said}");
    assert_eq!(
        said.matches(": note: work notices go from").count(),
        2,
        "{said}"
    );
    assert!(said.contains("from `peer` to `lead`"), "{said}");
}

#[test]
fn ac_021_prompt_files_are_read_beside_the_score_and_never_through_a_link() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lead.md"), "## Responsibility\nLead.\n").unwrap();
    std::fs::write(dir.path().join("secret"), "not a card").unwrap();
    std::os::unix::fs::symlink(dir.path().join("secret"), dir.path().join("peer.md")).unwrap();
    let score = dir.path().join("pair.toml");
    std::fs::write(
        &score,
        "descant_score = 1\nfounder = \"lead\"\n\n[roles.lead]\nmay_start = [\"peer\"]\n\
         prompt_file = \"lead.md\"\n\n[roles.peer]\nprompt_file = \"peer.md\"\n",
    )
    .unwrap();
    let (ok, said) = check(&[&score]);
    assert!(!ok, "{said}");
    let shown = score.display().to_string();
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(
        said.starts_with(&format!(
            "{shown}:9:15: prompt file `peer.md` of role `peer`: it is a symbolic link"
        )),
        "{said}"
    );
    std::fs::remove_file(dir.path().join("peer.md")).unwrap();
    std::fs::write(dir.path().join("peer.md"), "Peer.\n").unwrap();
    let (ok, said) = check(&[&score]);
    assert!(ok, "{said}");
}
