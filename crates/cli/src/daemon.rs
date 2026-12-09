//! `descant daemon start | stop | status`. Only these, and `team found` when no daemon runs,
//! start or stop the daemon (FEAT-002 design, "One binary, several roles"); `run` is the daemon
//! itself.

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use descant_client::{Client, ClientError, read_credential};
use descant_protocol::{Credential, Refusal, StateDir};

/// How long `start` and `stop` wait for the daemon to answer or to go.
const WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);

/// A connection to the daemon, with the Human's credential to call it with.
pub(crate) fn as_human(state: &StateDir) -> Result<(Client, Credential), String> {
    let client = Client::connect(state, "cli").map_err(|e| e.to_string())?;
    let credential = read_credential(&state.human_credential()).map_err(|e| e.to_string())?;
    Ok((client, credential))
}

pub(crate) fn start(state: &StateDir) -> Result<(), String> {
    start_telling(
        state,
        &mut std::io::stdout(),
        descant_client::ANSWER_TIMEOUT,
    )
}

/// Starts the daemon of `state`, saying so on `out`: stdout for `descant daemon start`, stderr
/// for `descant mcp`, whose stdout is MCP's. Notices go to stderr either way. A daemon that
/// does not answer within `probe` is taken as not running.
pub(crate) fn start_telling(
    state: &StateDir,
    out: &mut dyn Write,
    probe: Duration,
) -> Result<(), String> {
    match Client::connect_within(state, "cli", probe) {
        Ok(client) => {
            let _ = writeln!(
                out,
                "the daemon is already running (descant {})",
                client.daemon_version()
            );
            return Ok(());
        }
        Err(e) if e.refusal() == Some(Refusal::DaemonUnreachable) => {}
        Err(e) => return Err(e.to_string()),
    }
    // A place for the daemon's log: the directory, made or checked so that nothing is written
    // there before it is known to be the user's alone. A log that is not a plain file (a link
    // placed earlier) is then refused, not followed.
    state
        .create_private()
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
    // The downgrade notice comes before the daemon starts, so before it migrates (REQ-042).
    // Without knowing whether one is due, the daemon is not started: a database that cannot be
    // read now, or a newer one, is refused here.
    let shown = descant_daemon::upgrade_notice(state)
        .map_err(|e| format!("refusing to start the daemon: {e}"))?;
    if let Some(notice) = &shown {
        eprintln!("notice: {notice}");
    }
    let exe = std::env::current_exe().map_err(|e| format!("finding the descant binary: {e}"))?;
    let mut child = Command::new(exe)
        .args(["daemon", "run"])
        // The state directory this start was given, which may not be the environment's: the
        // one in `descant mcp --attended --state-dir`.
        .env("DESCANT_STATE_DIR", state.root())
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log.try_clone().map_err(|e| e.to_string())?)
        // Its own process group: a Ctrl-C in this terminal does not reach it.
        .process_group(0)
        .spawn()
        .map_err(|e| format!("starting the daemon: {e}"))?;

    let deadline = Instant::now() + WAIT;
    loop {
        // Within the probe's time: a daemon that holds the state but does not answer is not
        // waited on, and the child that cannot take its place is seen to have ended.
        if let Ok(client) = Client::connect_within(state, "cli", probe) {
            // What else the daemon said the Human must know as it started, such as where the
            // copy of the database is.
            let mut said = String::new();
            let _ = log.seek(SeekFrom::Start(from));
            let _ = log.read_to_string(&mut said);
            for notice in notices(&said) {
                if shown.as_deref() != Some(notice) {
                    eprintln!("notice: {notice}");
                }
            }
            let _ = writeln!(
                out,
                "the daemon is running (descant {})",
                client.daemon_version()
            );
            // Its pid is in `descant daemon status`: when two starts race, the daemon that
            // answers may be the other one's child, not this one's.
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            let mut said = String::new();
            let _ = log.seek(SeekFrom::Start(from));
            let _ = log.read_to_string(&mut said);
            // The notice shown above is not repeated; where the copy is, and why the daemon
            // ended, are new.
            let said: Vec<&str> = said
                .lines()
                .filter(|line| shown.is_none() || notice(line) != shown.as_deref())
                .collect();
            return Err(format!(
                "the daemon did not start ({status}): {}",
                said.join("\n").trim_end()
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

/// The notices among the lines a daemon wrote to its log: `descant daemon: notice: <text>`.
fn notices(log: &str) -> Vec<&str> {
    log.lines().filter_map(notice).collect()
}

/// The notice a line of the daemon's log gives, if it is one.
fn notice(line: &str) -> Option<&str> {
    line.strip_prefix("descant daemon: notice: ")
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
        // Gone once its socket file is: the daemon removes it after closing the store.
        if gone(Client::connect(state, "cli")) && !state.socket().exists() {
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

/// How `daemon status` and `health` describe a daemon that answered.
pub(crate) fn running(pid: u32, daemon: &str, protocol: u32) -> String {
    format!("running, pid {pid}, descant {daemon}, protocol {protocol}")
}

pub(crate) fn status(state: &StateDir) -> Result<(), String> {
    let (mut client, credential) = as_human(state)?;
    let status = client
        .daemon_status(&credential)
        .map_err(|e| e.to_string())?;
    println!(
        "daemon: {}",
        running(status.pid, &status.daemon, status.protocol)
    );
    if status.teams.is_empty() {
        println!("teams: none");
    }
    for team in status.teams {
        let closed = if team.closed { ", closed" } else { "" };
        println!("team {} (score {}{closed})", team.name, team.score);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::notices;

    #[test]
    fn only_the_daemons_notices_are_passed_on() {
        let log = "descant daemon: notice: upgrading the state database\n\
                   descant daemon 0.0.0 (protocol 1, pid 7) serving on /s/daemon.sock\n\
                   descant daemon: something else\n\
                   a worker wrote notice: this\n";
        assert_eq!(notices(log), ["upgrading the state database"]);
    }
}
