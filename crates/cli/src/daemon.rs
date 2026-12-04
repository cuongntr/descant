//! `descant daemon start | stop | status`. Only these start or stop the daemon (FEAT-002
//! design, "One binary, several roles"); `run` is the daemon itself.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use descant_client::{Client, ClientError, read_credential};
use descant_protocol::{MustExist, Refusal, StateDir};

/// How long `start` and `stop` wait for the daemon to answer or to go.
const WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);

pub(crate) fn start(state: &StateDir) -> Result<(), String> {
    if let Ok(client) = Client::connect(state, "cli") {
        println!(
            "the daemon is already running (descant {})",
            client.daemon_version()
        );
        return Ok(());
    }
    // The daemon checks the directory's permissions itself; this only makes a place for its
    // log, private if it is new.
    if let Some(parent) = state.root().parent() {
        fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    match DirBuilder::new().mode(0o700).create(state.root()) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => {
            return Err(format!("creating {}: {e}", state.root().display()));
        }
        _ => {}
    }
    // Nothing is written there before the directory is known to be the user's alone; then a
    // log that is not a plain file (a link placed earlier) is refused, not followed.
    state
        .check_private(MustExist::Directory)
        .map_err(|e| format!("refusing to start the daemon: {e}"))?;
    let log_path = state.log();
    if fs::symlink_metadata(&log_path).is_ok_and(|meta| !meta.file_type().is_file()) {
        return Err(format!(
            "{} is not a plain file; remove it and start again",
            log_path.display()
        ));
    }
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .read(true)
        .mode(0o600)
        .open(&log_path)
        .map_err(|e| format!("opening {}: {e}", log_path.display()))?;
    let from = log.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| format!("finding the descant binary: {e}"))?;
    let mut child = Command::new(exe)
        .args(["daemon", "run"])
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log.try_clone().map_err(|e| e.to_string())?)
        // Its own process group: a Ctrl-C in this terminal does not reach it.
        .process_group(0)
        .spawn()
        .map_err(|e| format!("starting the daemon: {e}"))?;

    let deadline = Instant::now() + WAIT;
    loop {
        if let Ok(client) = Client::connect(state, "cli") {
            println!(
                "the daemon is running (descant {}, pid {})",
                client.daemon_version(),
                child.id()
            );
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            let mut said = String::new();
            let _ = log.seek(SeekFrom::Start(from));
            let _ = log.read_to_string(&mut said);
            return Err(format!(
                "the daemon did not start ({status}): {}",
                said.trim_end()
            ));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "the daemon did not answer within {}s; see {}",
                WAIT.as_secs(),
                log_path.display()
            ));
        }
        std::thread::sleep(POLL);
    }
}

pub(crate) fn stop(state: &StateDir) -> Result<(), String> {
    let mut client = match Client::connect(state, "cli") {
        Ok(client) => client,
        Err(e) if e.refusal() == Some(Refusal::DaemonUnreachable) => {
            println!("no daemon is running");
            return Ok(());
        }
        Err(e) => return Err(e.to_string()),
    };
    let credential = read_credential(&state.human_credential()).map_err(|e| e.to_string())?;
    client.stop(&credential).map_err(|e| e.to_string())?;
    drop(client);
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if gone(Client::connect(state, "cli")) {
            println!("the daemon stopped");
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
    Err(format!(
        "the daemon did not stop within {}s",
        WAIT.as_secs()
    ))
}

fn gone(connect: Result<Client, ClientError>) -> bool {
    matches!(connect, Err(e) if e.refusal() == Some(Refusal::DaemonUnreachable))
}

pub(crate) fn status(state: &StateDir) -> Result<(), String> {
    let mut client = Client::connect(state, "cli").map_err(|e| e.to_string())?;
    let credential = read_credential(&state.human_credential()).map_err(|e| e.to_string())?;
    let status = client.status(&credential).map_err(|e| e.to_string())?;
    println!(
        "daemon: running, pid {}, descant {}, protocol {}",
        status.pid, status.daemon, status.protocol
    );
    if status.teams.is_empty() {
        println!("teams: none");
    }
    for team in status.teams {
        println!("team {} (score {})", team.name, team.score);
    }
    Ok(())
}
