//! `descant team found`: the Human founds a team from a score and takes its founder's role.
//! `descant team close`: the Human closes a team, whose workers stop.

use std::path::Path;
use std::time::Duration;

use descant_client::Client;
use descant_protocol::{FoundArgs, ReadScore, Refusal, StateDir};
use descant_score::PromptFiles;

use crate::daemon;

/// Founds a team from `score`: the name of a shipped score, or a score file. The score is
/// checked here first, so its findings show with the file's name; the daemon checks it again.
/// Starts the daemon when none runs.
pub(crate) fn found(state: &StateDir, score: &str, name: Option<String>) -> Result<(), String> {
    let (read, files) = read(score)?;
    let checked = match descant_score::check_with(&read.text, &files) {
        Ok(checked) => checked,
        Err(findings) => {
            crate::print_findings(score, &findings);
            return Err(format!("score `{score}` has {} finding(s)", findings.len()));
        }
    };
    if let Err(e) = Client::connect(state, "cli")
        && e.refusal() == Some(Refusal::DaemonUnreachable)
    {
        daemon::start(state)?;
    }
    let (mut client, credential) = daemon::as_human(state)?;
    // The team's workers run where it is founded.
    let here = std::env::current_dir().map_err(|e| format!("reading this directory: {e}"))?;
    let args = FoundArgs {
        score: read.name,
        score_text: read.text,
        directory: here.to_string_lossy().into_owned(),
        name,
        prompts: read.prompts,
    };
    let founded = client.found(&credential, args).map_err(|e| e.to_string())?;
    println!(
        "team {} founded from {score} in {}; you are participant {} in role `{}`",
        founded.team,
        here.display(),
        founded.participant,
        founded.role
    );
    if checked.score.has_work_rules() {
        println!("{VERIFICATION_TRUST}");
    }
    Ok(())
}

/// What `team found` says of verification for a team with work rules (FEAT-004 design,
/// "Security"): its command is the repository's code, run as the Human.
pub(crate) const VERIFICATION_TRUST: &str = "verification runs the command this repository \
     names in .descant/verification.toml, read at each assignment's base commit, as you and with \
     your rights, as if you ran it by hand: reading it at the base keeps a writer from choosing \
     it, not the command from doing harm";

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
/// by its file name without `.toml`. With it, its prompt files: embedded for a shipped score,
/// read beside the file otherwise; and each file's text or why it could not be read, for
/// [`descant_score::check_with`].
pub(crate) fn read(score: &str) -> Result<(ReadScore, PromptFiles), String> {
    let path = Path::new(score);
    if !path.exists()
        && let Some(text) = descant_score::shipped(score)
    {
        let files = descant_score::shipped_prompts(score);
        return Ok((read_score(score.to_owned(), text.to_owned(), &files), files));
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
    let files = prompt_files_beside(path, &text);
    Ok((read_score(name, text, &files), files))
}

/// The prompt files `text` names, read from the directory of the score file at `path`.
pub(crate) fn prompt_files_beside(path: &Path, text: &str) -> PromptFiles {
    let directory = path.parent().unwrap_or(Path::new("."));
    let names = descant_score::prompt_files(text);
    descant_client::read_prompt_files(directory, &names, descant_score::MAX_CARD)
}

/// The score as `team.found` carries it: the texts of the files that could be read.
fn read_score(name: String, text: String, files: &PromptFiles) -> ReadScore {
    let prompts = files
        .iter()
        .filter_map(|(path, read)| read.as_ref().ok().map(|t| (path.clone(), t.clone())))
        .collect();
    ReadScore {
        name,
        text,
        prompts,
    }
}

/// What `descant mcp --attended` needs of this binary for the tool `found`: the score read as
/// `descant team found` reads it, and the daemon started as it starts it, saying so on stderr.
pub(crate) struct Founding;

impl descant_mcp::Founding for Founding {
    fn read_score(&self, score: &str) -> Result<ReadScore, String> {
        let (read, files) = read(score)?;
        // Checked here first, as `descant team found` checks it: a score with findings founds
        // nothing and starts no daemon.
        if let Err(findings) = descant_score::check_with(&read.text, &files) {
            let said: Vec<String> = findings.iter().map(|f| format!("{score}:{f}")).collect();
            return Err(format!(
                "score `{score}` has {} finding(s):\n{}",
                findings.len(),
                said.join("\n")
            ));
        }
        Ok(read)
    }

    fn start_daemon(&self, state: &StateDir) -> Result<(), String> {
        // An attended session's server waits a second for a daemon, as it does for any call.
        daemon::start_telling(state, &mut std::io::stderr(), Duration::from_secs(1))
    }
}
