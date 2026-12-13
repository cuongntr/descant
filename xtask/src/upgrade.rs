//! `cargo xtask upgrade-check`: state written by the Phase 1 release, migrated on first start
//! (FEAT-004 AC-019). Part of `cargo xtask exit`, and run alone as well.
//!
//! It downloads release [`PHASE_1`]'s archive for this machine with `gh`, checks it against its
//! published SHA-256 and unpacks it; with that binary it founds a team, starts a worker and sends
//! it a mail, and stops the daemon. Then this tree's `descant` starts on the same state: its
//! first line must be the downgrade notice, a backup must lie beside the database, and the team
//! and its mail must be reported as before. Last, the release's binary must refuse the upgraded
//! database and read the backup put back in its place, as the notice tells a person to do.
//!
//! The worker is a stand-in `pi` that never answers, so no agent runs and no quota is spent. The
//! state directory is under the system's temporary directory: the daemon's socket path must stay
//! within `SUN_LEN`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The release whose state is migrated: the last of Phase 1.
pub const PHASE_1: &str = "v0.0.2";

/// The mail line `status` gives for the mail the release sends, before and after the upgrade.
const MAIL_LINE: &str = "mail 1: 1 (the Human) -> 2 (lead), recorded";

/// The first line `daemon start` prints when it migrates.
const NOTICE: &str = "notice: upgrading the state database";

/// A stand-in `pi` that gives the version Phase 1 tested and then waits, answering nothing.
const STAND_IN_PI: &str =
    "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 1.8.0; exit 0; fi\nexec cat >/dev/null\n";

/// Runs the check: whether it passed, and a transcript of every command with what it printed.
pub fn upgrade_check(root: &Path, target: &Path) -> Result<(bool, String), String> {
    let mut log = Transcript::default();
    let released = match release_binary(target, &mut log) {
        Ok(path) => path,
        Err(e) => {
            log.line(&format!("FAILED: {e}"));
            return Ok((false, log.text));
        }
    };
    let mut build = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    build
        .args(["build", "-q", "-p", "descant-cli"])
        .current_dir(root);
    let status = build.status().map_err(|e| format!("cargo build: {e}"))?;
    if !status.success() {
        return Err("cargo build -p descant-cli failed".into());
    }
    let current = target.join("debug/descant");
    let world = World::new()?;
    let passed = scenario(&world, &released, &current, &mut log);
    // Whatever happened, no daemon is left running and nothing is left behind.
    let _ = world.run(&current, &["daemon", "stop"]);
    let _ = world.run(&released, &["daemon", "stop"]);
    let _ = std::fs::remove_dir_all(&world.root);
    match passed {
        Ok(()) => {
            log.line("upgrade check passed");
            Ok((true, log.text))
        }
        Err(e) => {
            log.line(&format!("FAILED: {e}"));
            Ok((false, log.text))
        }
    }
}

/// What was run and what it said, as a person would read it.
#[derive(Default)]
struct Transcript {
    text: String,
}

impl Transcript {
    fn line(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push('\n');
    }

    fn ran(&mut self, who: &str, args: &[&str], said: &Said) {
        self.line(&format!("$ {who} {}", args.join(" ")));
        for line in said.stderr.lines().chain(said.stdout.lines()) {
            self.line(&format!("  {line}"));
        }
        if !said.ok {
            self.line("  (exited with an error)");
        }
    }
}

/// The release's archive for this machine, downloaded, checked and unpacked; its `descant`.
fn release_binary(target: &Path, log: &mut Transcript) -> Result<PathBuf, String> {
    let host = crate::exit::host_target()?;
    let dir = target.join("upgrade-check");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let archive = format!("descant-cli-{host}.tar.xz");
    let sum = format!("{archive}.sha256");
    let steps: [(&str, Vec<&str>); 3] = [
        (
            "gh",
            vec![
                "release",
                "download",
                PHASE_1,
                "--pattern",
                &archive,
                "--pattern",
                &sum,
            ],
        ),
        ("sha256sum", vec!["--check", &sum]),
        ("tar", vec!["-xJf", &archive]),
    ];
    for (program, args) in steps {
        let out = Command::new(program)
            .args(&args)
            .current_dir(&dir)
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        let said = Said::of(&out);
        log.ran(program, &args, &said);
        if !said.ok {
            return Err(format!("{program} failed"));
        }
    }
    Ok(dir.join(format!("descant-cli-{host}/descant")))
}

/// A command's result.
struct Said {
    ok: bool,
    stdout: String,
    stderr: String,
}

impl Said {
    fn of(out: &std::process::Output) -> Self {
        Self {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
}

/// A person's machine of its own: state, configuration, home, a working directory and a `PATH`
/// with the stand-in `pi` and the system's tools only.
struct World {
    root: PathBuf,
}

impl World {
    fn new() -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let root = std::env::temp_dir().join(format!(
            "descant-upgrade-check-{}-{stamp}",
            std::process::id()
        ));
        for dir in ["bin", "config", "home", "work"] {
            std::fs::create_dir_all(root.join(dir)).map_err(|e| format!("{dir}: {e}"))?;
        }
        let pi = root.join("bin/pi");
        std::fs::write(&pi, STAND_IN_PI).map_err(|e| format!("pi: {e}"))?;
        let mut mode = std::fs::metadata(&pi)
            .map_err(|e| e.to_string())?
            .permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
        std::fs::set_permissions(&pi, mode).map_err(|e| e.to_string())?;
        Ok(Self { root })
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    fn run(&self, binary: &Path, args: &[&str]) -> Result<Said, String> {
        let out = Command::new(binary)
            .args(args)
            .current_dir(self.root.join("work"))
            .env("DESCANT_STATE_DIR", self.state())
            .env("DESCANT_CONFIG_DIR", self.root.join("config"))
            .env("HOME", self.root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("PI_CODING_AGENT_DIR")
            .output()
            .map_err(|e| format!("{}: {e}", binary.display()))?;
        Ok(Said::of(&out))
    }

    /// The backups beside the database.
    fn backups(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.state())
            .map(|dir| {
                dir.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|e| e == "bak"))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// The steps, each checked; the first that fails says why.
fn scenario(
    world: &World,
    released: &Path,
    current: &Path,
    log: &mut Transcript,
) -> Result<(), String> {
    let old = format!("descant {PHASE_1}");
    let new = "descant (this tree)";
    let step = |log: &mut Transcript, who: &str, binary: &Path, args: &[&str]| {
        let said = world.run(binary, args)?;
        log.ran(who, args, &said);
        Ok::<Said, String>(said)
    };
    let must = |said: Said, what: &str| -> Result<Said, String> {
        if said.ok {
            Ok(said)
        } else {
            Err(format!("{what} failed"))
        }
    };
    must(
        step(
            log,
            &old,
            released,
            &["team", "found", "slp", "--name", "phase1"],
        )?,
        "founding a team",
    )?;
    must(
        step(log, &old, released, &["start", "lead", "--agent", "pi"])?,
        "starting a worker",
    )?;
    must(
        step(
            log,
            &old,
            released,
            &[
                "send",
                "--to",
                "lead",
                "--client-id",
                "phase-1",
                "written by the Phase 1 release",
            ],
        )?,
        "sending a mail",
    )?;
    let before = must(step(log, &old, released, &["status"])?, "status")?;
    if !before.stdout.contains(MAIL_LINE) {
        return Err(format!("the release's status lacks `{MAIL_LINE}`"));
    }
    must(step(log, &old, released, &["daemon", "stop"])?, "stopping")?;
    if !world.backups().is_empty() {
        return Err("a backup before any upgrade".into());
    }

    let started = must(
        step(log, new, current, &["daemon", "start"])?,
        "the first start",
    )?;
    let first = started.stderr.lines().next().unwrap_or_default();
    if !first.starts_with(NOTICE) || !first.contains("from version 5") {
        return Err(format!(
            "the first line is not the downgrade notice: {first}"
        ));
    }
    let backups = world.backups();
    if backups.len() != 1 {
        return Err(format!("{} backups beside the database", backups.len()));
    }
    let after = must(step(log, new, current, &["status"])?, "status")?;
    if !after.stdout.contains(MAIL_LINE) || !after.stdout.contains("team phase1 (score slp)") {
        return Err("the team or its mail is not reported as before".into());
    }
    must(step(log, new, current, &["daemon", "stop"])?, "stopping")?;

    let refused = step(log, &old, released, &["daemon", "start"])?;
    if refused.ok {
        return Err("the release started on the upgraded database".into());
    }
    // As the notice says: the database and its -wal and -shm files removed, the copy put back.
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(world.state().join(format!("descant.db{suffix}")));
    }
    std::fs::copy(&backups[0], world.state().join("descant.db"))
        .map_err(|e| format!("putting the backup back: {e}"))?;
    log.line("(the backup put in the database's place, as the notice says)");
    must(
        step(log, &old, released, &["daemon", "start"])?,
        "the release on its backup",
    )?;
    let back = must(step(log, &old, released, &["status"])?, "status")?;
    if !back.stdout.contains(MAIL_LINE) {
        return Err("the backup lacks the release's mail".into());
    }
    must(step(log, &old, released, &["daemon", "stop"])?, "stopping")?;
    Ok(())
}
