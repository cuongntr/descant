//! Repository tasks, run as `cargo xtask <task>` (the alias is in `.cargo/config.toml`).
//!
//! - `verify`: everything a change must pass before it is handed back, Descant's extension for
//!   pi (`adapters/pi`, built with Node) included.
//! - `check-deps [--manifest-path <Cargo.toml>]`: the crate dependency direction alone.
//! - `offline`: the brief's offline scenarios with no network (`offline.rs`), skipped where the
//!   system forbids an unprivileged network namespace. `offline-inside` is its second half, which
//!   it runs inside the namespace.
//! - `exit`: the exit suite of FEAT-002, FEAT-003 and FEAT-004 with the real agents (`exit.rs`),
//!   recorded under `docs/research/`.
//! - `upgrade-check`: state written by the Phase 1 release, migrated by this tree's binary
//!   (`upgrade.rs`, FEAT-004 AC-019); part of `exit`.

mod deps;
mod exit;
mod offline;
mod upgrade;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("verify") => verify(),
        Some("check-deps") => check_deps(manifest_arg(&args[1..])),
        Some("offline") => offline::offline(&target_dir()),
        Some("exit") => exit::exit(&root(), &target_dir()),
        Some("upgrade-check") => upgrade_check(),
        Some("offline-inside") if args.len() == 2 => offline::inside(Path::new(&args[1])),
        _ => Err(
            "usage: cargo xtask <verify | check-deps [--manifest-path <Cargo.toml>] | offline | exit | upgrade-check>"
                .into(),
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn manifest_arg(args: &[String]) -> Option<PathBuf> {
    match args {
        [flag, path] if flag == "--manifest-path" => Some(PathBuf::from(path)),
        _ => None,
    }
}

/// Runs each step in order and stops at the first failure.
fn verify() -> Result<(), String> {
    // First, since the binary embeds what it builds.
    eprintln!("xtask verify: pi extension, generated from the schema and built");
    pi_extension_fresh()?;
    let cargo_steps: [(&str, &[&str]); 3] = [
        ("format", &["fmt", "--all", "--", "--check"]),
        (
            "lint",
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
        ("test", &["test", "--workspace"]),
    ];
    for (name, args) in cargo_steps {
        eprintln!("xtask verify: {name}");
        run_cargo(args).map_err(|e| format!("{name} failed: {e}"))?;
    }
    eprintln!("xtask verify: pi extension, type check and tests");
    pi_extension_tests()?;
    eprintln!("xtask verify: dependency direction");
    check_deps(None)?;
    // Last: it builds nothing the test step has not, and skips where it cannot run.
    eprintln!("xtask verify: offline scenarios, with no network");
    offline::offline(&target_dir())?;
    eprintln!("xtask verify: all steps passed");
    Ok(())
}

/// `upgrade-check` alone: its transcript, and whether it passed.
fn upgrade_check() -> Result<(), String> {
    let (passed, text) = upgrade::upgrade_check(&root(), &target_dir())?;
    eprint!("{text}");
    if passed {
        Ok(())
    } else {
        Err("the upgrade check failed".into())
    }
}

/// The workspace's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Cargo's target directory.
fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root().join("target"), PathBuf::from)
}

/// The pi extension's package.
fn adapter() -> PathBuf {
    root().join("adapters/pi")
}

/// What the extension's build commits: its types generated from the schema, and the bundle the
/// binary embeds.
const PI_GENERATED: [&str; 2] = ["src/generated/control.ts", "dist/descant-pi.js"];

/// Generates the extension's types from the committed schema and builds it, and fails when
/// either changed: what is committed must be what the schema and the sources give.
fn pi_extension_fresh() -> Result<(), String> {
    let dir = adapter();
    if !dir.join("node_modules").exists() {
        run_npm(&["ci"], &[])?;
    }
    let read = |file: &str| std::fs::read(dir.join(file)).ok();
    let before: Vec<Option<Vec<u8>>> = PI_GENERATED.iter().map(|f| read(f)).collect();
    run_npm(&["run", "generate"], &[])?;
    run_npm(&["run", "build"], &[])?;
    let changed: Vec<&str> = PI_GENERATED
        .iter()
        .zip(before)
        .filter(|(file, before)| read(file) != *before)
        .map(|(file, _)| *file)
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    Err(format!(
        "adapters/pi/{} did not match the schema and the sources, and were built again; review \
         and commit them",
        changed.join(", adapters/pi/")
    ))
}

/// Type-checks the extension and runs its tests, those against a daemon with the `descant`
/// binary of this tree, which the test step has just built (with the daemon's test hooks, which
/// act only when a test sets their variables).
fn pi_extension_tests() -> Result<(), String> {
    let descant = target_dir().join("debug/descant");
    if !descant.is_file() {
        return Err(format!(
            "{} was not built by the test step",
            descant.display()
        ));
    }
    let descant = descant
        .to_str()
        .ok_or("the target directory is not UTF-8")?;
    run_npm(&["run", "typecheck"], &[])?;
    run_npm(&["test"], &[("DESCANT_BIN", descant)])
}

fn run_npm(args: &[&str], env: &[(&str, &str)]) -> Result<(), String> {
    let status = Command::new("npm")
        .args(args)
        .envs(env.iter().copied())
        .current_dir(adapter())
        .status()
        .map_err(|e| {
            format!(
                "npm {}: {e} (the pi extension needs Node 24 and npm)",
                args.join(" ")
            )
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("npm {} exited with {status}", args.join(" ")))
    }
}

fn check_deps(manifest: Option<PathBuf>) -> Result<(), String> {
    let metadata = cargo_metadata(manifest)?;
    let violations = deps::check(&metadata)?;
    if violations.is_empty() {
        return Ok(());
    }
    for v in &violations {
        eprintln!("  {v}");
    }
    Err(format!(
        "{} dependency rule(s) broken (rules: xtask/src/deps.rs)",
        violations.len()
    ))
}

fn cargo() -> Command {
    // Cargo sets $CARGO for the programs it runs, so the same toolchain is used throughout.
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn run_cargo(args: &[&str]) -> Result<(), String> {
    let status = cargo().args(args).status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cargo exited with {status}"))
    }
}

fn cargo_metadata(manifest: Option<PathBuf>) -> Result<serde_json::Value, String> {
    let mut cmd = cargo();
    cmd.args([
        "metadata",
        "--format-version",
        "1",
        "--no-deps",
        "--offline",
    ]);
    if let Some(path) = manifest {
        cmd.arg("--manifest-path").arg(path);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata output: {e}"))
}
