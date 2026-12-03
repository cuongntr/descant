//! Repository tasks, run as `cargo xtask <task>` (the alias is in `.cargo/config.toml`).
//!
//! - `verify`: everything a change must pass before it is handed back.
//! - `check-deps [--manifest-path <Cargo.toml>]`: the crate dependency direction alone.

mod deps;

use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("verify") => verify(),
        Some("check-deps") => check_deps(manifest_arg(&args[1..])),
        _ => Err("usage: cargo xtask <verify | check-deps [--manifest-path <Cargo.toml>]>".into()),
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
    eprintln!("xtask verify: dependency direction");
    check_deps(None)?;
    eprintln!("xtask verify: all steps passed");
    Ok(())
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
