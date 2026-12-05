//! `descant team found`: the Human founds a team from a score and takes its founder's role.

use std::path::Path;

use descant_client::{Client, read_credential};
use descant_protocol::{FoundArgs, Refusal, StateDir};

use crate::daemon;

/// Founds a team from `score`: the name of a shipped score, or a score file. The score is
/// checked here first, so its findings show with the file's name; the daemon checks it again.
/// Starts the daemon when none runs.
pub(crate) fn found(state: &StateDir, score: &str, name: Option<String>) -> Result<(), String> {
    let (score_name, text) = read(score)?;
    if let Err(findings) = descant_score::check(&text) {
        for finding in &findings {
            println!("{score}:{finding}");
        }
        return Err(format!("score `{score}` has {} finding(s)", findings.len()));
    }
    let mut client = match Client::connect(state, "cli") {
        Err(e) if e.refusal() == Some(Refusal::DaemonUnreachable) => {
            daemon::start(state)?;
            Client::connect(state, "cli").map_err(|e| e.to_string())?
        }
        connected => connected.map_err(|e| e.to_string())?,
    };
    let credential = read_credential(&state.human_credential()).map_err(|e| e.to_string())?;
    let args = FoundArgs {
        score: score_name,
        score_text: text,
        name,
    };
    let founded = client.found(&credential, args).map_err(|e| e.to_string())?;
    println!(
        "team {} founded from {score}; you are participant {} in role `{}`",
        founded.team, founded.participant, founded.role
    );
    Ok(())
}

/// A shipped score by name, unless a file of that name exists; otherwise a score file, named
/// by its file name without `.toml`.
fn read(score: &str) -> Result<(String, String), String> {
    let path = Path::new(score);
    if !path.exists()
        && let Some((name, text)) = descant_score::SHIPPED.iter().find(|(n, _)| *n == score)
    {
        return Ok(((*name).to_owned(), (*text).to_owned()));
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
