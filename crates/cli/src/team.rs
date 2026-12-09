//! `descant team found`: the Human founds a team from a score and takes its founder's role.
//! `descant team close`: the Human closes a team, whose workers stop.

use std::path::Path;
use std::time::Duration;

use descant_client::Client;
use descant_protocol::{FoundArgs, Refusal, StateDir};

use crate::daemon;

/// Founds a team from `score`: the name of a shipped score, or a score file. The score is
/// checked here first, so its findings show with the file's name; the daemon checks it again.
/// Starts the daemon when none runs.
pub(crate) fn found(state: &StateDir, score: &str, name: Option<String>) -> Result<(), String> {
    let (score_name, text) = read(score)?;
    if let Err(findings) = descant_score::check(&text) {
        crate::print_findings(score, &findings);
        return Err(format!("score `{score}` has {} finding(s)", findings.len()));
    }
    if let Err(e) = Client::connect(state, "cli")
        && e.refusal() == Some(Refusal::DaemonUnreachable)
    {
        daemon::start(state)?;
    }
    let (mut client, credential) = daemon::as_human(state)?;
    // The team's workers run where it is founded.
    let here = std::env::current_dir().map_err(|e| format!("reading this directory: {e}"))?;
    let args = FoundArgs {
        score: score_name,
        score_text: text,
        directory: here.to_string_lossy().into_owned(),
        name,
    };
    let founded = client.found(&credential, args).map_err(|e| e.to_string())?;
    println!(
        "team {} founded from {score} in {}; you are participant {} in role `{}`",
        founded.team,
        here.display(),
        founded.participant,
        founded.role
    );
    Ok(())
}

/// Closes `team`: its workers stop, and it takes no call from then on.
pub(crate) fn close(state: &StateDir, team: &str) -> Result<(), String> {
    let (mut client, credential) = daemon::as_human(state)?;
    let closed = client.close(&credential, team).map_err(|e| e.to_string())?;
    println!(
        "team {team} closed; {} worker(s) stopped, {} mail(s) left unacknowledged",
        closed.workers, closed.unacknowledged
    );
    Ok(())
}

/// A shipped score by name, unless a file of that name exists; otherwise a score file, named
/// by its file name without `.toml`.
pub(crate) fn read(score: &str) -> Result<(String, String), String> {
    let path = Path::new(score);
    if !path.exists()
        && let Some(text) = descant_score::shipped(score)
    {
        return Ok((score.to_owned(), text.to_owned()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| {
        let shipped: Vec<&str> = descant_score::SHIPPED.iter().map(|(n, _)| *n).collect();
        format!(
            "cannot read score {score}: {e}; the shipped scores are {}",
            shipped.join(", ")
        )
    })?;
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(score)
        .to_owned();
    Ok((name, text))
}

/// What `descant mcp --attended` needs of this binary for the tool `found`: the score read as
/// `descant team found` reads it, and the daemon started as it starts it, saying so on stderr.
pub(crate) struct Founding;

impl descant_mcp::Founding for Founding {
    fn read_score(&self, score: &str) -> Result<(String, String), String> {
        let (name, text) = read(score)?;
        // Checked here first, as `descant team found` checks it: a score with findings founds
        // nothing and starts no daemon.
        if let Err(findings) = descant_score::check(&text) {
            let said: Vec<String> = findings.iter().map(|f| format!("{score}:{f}")).collect();
            return Err(format!(
                "score `{score}` has {} finding(s):\n{}",
                findings.len(),
                said.join("\n")
            ));
        }
        Ok((name, text))
    }

    fn start_daemon(&self, state: &StateDir) -> Result<(), String> {
        // An attended session's server waits a second for a daemon, as it does for any call.
        daemon::start_telling(state, &mut std::io::stderr(), Duration::from_secs(1))
    }
}
