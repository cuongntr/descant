//! Runs the real `check-deps` task against fixture workspaces.

use std::path::Path;
use std::process::Command;

fn check_deps(manifest: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["check-deps", "--manifest-path"])
        .arg(manifest)
        .output()
        .expect("xtask runs")
}

#[test]
fn a_crate_depending_against_the_direction_is_refused() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/backwards/Cargo.toml");
    let out = check_deps(&fixture);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "the check passed a backwards edge: {stderr}"
    );
    assert!(
        stderr.contains("descant-domain -> descant-store"),
        "{stderr}"
    );
}

#[test]
fn this_workspace_follows_the_direction() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let out = check_deps(&root);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_crate_other_than_store_reaching_the_database_is_refused() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/database/Cargo.toml");
    let out = check_deps(&fixture);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "the check passed daemon -> rusqlite: {stderr}"
    );
    assert!(
        stderr.contains("descant-daemon -> rusqlite: reserved to store"),
        "{stderr}"
    );
}
