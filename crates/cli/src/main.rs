//! The `descant` binary: argument parsing and wiring only. Subcommands arrive with the work
//! packages that need them.

mod assignment;
mod daemon;
mod health;
mod setup;
mod status;
mod team;

use std::io::IsTerminal;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use descant_protocol::tools::Tool;
use descant_protocol::{MailKind, MailText, SendArgs, StartArgs, StateDir, StopArgs};

#[derive(Debug, Parser)]
#[command(
    name = "descant",
    version,
    about = "Coordinates coding agents as teams"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start, stop or inspect the one daemon of this user.
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// Check score files.
    Score {
        #[command(subcommand)]
        action: ScoreAction,
    },
    /// Found teams.
    Team {
        #[command(subcommand)]
        action: TeamAction,
    },
    /// Report the health of the daemon, each team and each agent, with a fix for each problem;
    /// fails when there is one.
    Health,
    /// Start a worker for a role, or a stopped worker again, as the Human.
    Start {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The role to start a new worker for.
        #[arg(required_unless_present = "again", conflicts_with = "again")]
        role: Option<String>,
        /// A stopped worker's participant id, to start it again with its pending mail.
        #[arg(long)]
        again: Option<u64>,
        /// The agent the new worker runs (claude-code, codex or pi), instead of what
        /// `config.toml` sets for its role; kept for each start again.
        #[arg(long, conflicts_with = "again")]
        agent: Option<String>,
        /// The model the new worker runs, instead of what `config.toml` sets for its role; kept
        /// for each start again.
        #[arg(long, conflicts_with = "again")]
        model: Option<String>,
    },
    /// Stop a worker, as the Human.
    Stop {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The worker's participant id.
        participant: u64,
    },
    /// Retry a worker Descant holds after two failed turns of its model provider: its mail is
    /// offered to it again, marked redelivered.
    Retry {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The held worker's participant id.
        participant: u64,
    },
    /// Create, dispatch, verify, decide, list and show assignments, as the Human's role in the
    /// team's score allows.
    Assignment {
        #[command(subcommand)]
        action: assignment::Action,
    },
    /// Read verification runs.
    Verification {
        #[command(subcommand)]
        action: assignment::VerificationAction,
    },
    /// Show the mail sent to you in every open team; reading it changes nothing.
    Inbox,
    /// Show each open team: participants, mail not yet acknowledged, what waits on whom, and
    /// the latest refusals.
    Status,
    /// Show what `status` shows in the terminal, updated each second, with each team's latest
    /// mail in every state and older mail page by page.
    View,
    /// Report an attended session's turn to the daemon, as the agent's hook for `event`, reading
    /// the hook's input on stdin. Prints only what the agent is to be given, and exits 0
    /// whatever happens, so the session goes on when Descant is absent.
    #[command(hide = true)]
    Hook {
        /// The agent whose hook this is: `claude-code` or `codex`.
        agent: String,
        /// The hook's event, such as `UserPromptSubmit`.
        event: String,
        /// The state directory of the Descant that set the hook up.
        #[arg(long)]
        state_dir: std::path::PathBuf,
        /// Claude Code's asynchronous `Stop` hook: wait to wake the session, and exit 2 with
        /// the wake's text on stderr when it is woken.
        #[arg(long)]
        wait: bool,
    },
    /// The tool `found` of an attended pi session, for Descant's extension in pi, which cannot
    /// read scores or start the daemon itself: reads the session and the tool's arguments as
    /// JSON on stdin, and prints the tool's answer as JSON, `{"result": …}` or `{"error": …}`.
    #[command(hide = true)]
    PiFound {
        /// The state directory of the Descant that set the session up.
        #[arg(long)]
        state_dir: std::path::PathBuf,
    },
    /// Serve Descant's tools to a coding agent over stdio, as the participant whose credential
    /// is in the file. The daemon names this command in each worker's configuration; `descant
    /// setup` names it with `--attended` in the Human's own agent's.
    Mcp {
        /// The participant's credential file.
        #[arg(
            long,
            required_unless_present = "attended",
            conflicts_with = "attended"
        )]
        credential_file: Option<std::path::PathBuf>,
        /// The tools a worker lists, their names joined by commas, as the daemon chose them at
        /// its launch from its role; `team,send,start,retry` when left out.
        #[arg(long, conflicts_with = "attended")]
        tools: Option<String>,
        /// Serve an attended session of the Human's: as that session, with the tools `team`,
        /// `send`, `start`, `retry`, the work tools, `found` and `attend`.
        #[arg(long)]
        attended: bool,
        /// The state directory of the Descant that set the session up.
        #[arg(long, requires = "attended")]
        state_dir: Option<std::path::PathBuf>,
    },
    /// List what setup changes in your own coding agents so that your sessions attend teams,
    /// with what that means; `--yes` makes the changes, `--remove` takes them out.
    Setup(setup::Args),
    /// Send a mail as the Human.
    Send {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The recipient: a participant id or a role name.
        #[arg(long)]
        to: String,
        /// Your identifier for this mail, so that sending it again records it once.
        #[arg(long)]
        client_id: String,
        /// What the mail is; in a team with work rules, `task`, `handback` and `rework` come
        /// only from the work commands.
        #[arg(long, value_enum)]
        kind: Option<KindArg>,
        /// The id of the mail this one answers: one you sent or received in the team.
        #[arg(long)]
        reply_to: Option<u64>,
        /// The mail's text.
        body: String,
    },
}

/// A mail kind as `send --kind` takes it; `alert` is Descant's own and not offered.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum KindArg {
    Task,
    Handback,
    Rework,
    Ask,
    Note,
}

impl From<KindArg> for MailKind {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Task => Self::Task,
            KindArg::Handback => Self::Handback,
            KindArg::Rework => Self::Rework,
            KindArg::Ask => Self::Ask,
            KindArg::Note => Self::Note,
        }
    }
}

#[derive(Debug, Subcommand)]
enum TeamAction {
    /// Found a team from a score; you take its founder's role. Starts the daemon if needed.
    Found {
        /// A shipped score (slp, lead-reviewer, lead-peer, council, advisor) or a score file.
        score: String,
        /// The team's name; the score's name when left out.
        #[arg(long)]
        name: Option<String>,
    },
    /// Close a team: its workers stop, and it takes no call. Its record and mail are kept.
    Close {
        /// The team's name.
        team: String,
    },
}

#[derive(Debug, Subcommand)]
enum ScoreAction {
    /// Report every finding of each file, with its line and the valid alternatives.
    Check {
        /// The score files.
        #[arg(required = true)]
        files: Vec<std::path::PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum DaemonAction {
    /// Start the daemon in the background, unless it runs already.
    Start,
    /// Stop the daemon.
    Stop,
    /// Run the daemon in this process, in the foreground.
    Run,
    /// Show the daemon's process, version and teams.
    Status,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Command::Hook {
        agent,
        event,
        state_dir,
        wait,
    } = &cli.command
    {
        return hook(agent, event, state_dir, *wait);
    }
    if let Command::PiFound { state_dir } = &cli.command {
        let mut input = String::new();
        // An unread input is answered as one that is not JSON.
        let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
        println!(
            "{}",
            descant_mcp::pi_found(&StateDir::at(state_dir), &team::Founding, &input)
        );
        return ExitCode::SUCCESS;
    }
    // The attended server's state directory is its argument, whatever the environment says.
    let outcome = if let Command::Mcp {
        attended: true,
        state_dir: Some(dir),
        ..
    } = &cli.command
    {
        descant_mcp::run_attended(StateDir::at(dir), &team::Founding).map_err(|e| e.to_string())
    } else {
        run(cli.command)
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("descant: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `descant start`, as the Human: the worker's id and isolation level, what its level does not
/// prevent (AC-010, AC-014), and any warning.
fn start(state: &StateDir, args: StartArgs) -> Result<(), String> {
    let (mut client, credential) = daemon::as_human(state)?;
    let started = client.start(&credential, args).map_err(|e| e.to_string())?;
    println!(
        "participant {}, isolation {}",
        started.participant, started.isolation
    );
    match started.isolation.as_str() {
        "none" => println!("{}.", status::NONE_PREVENTS_NOTHING),
        "worktree" => println!("{}.", status::WORKTREE_PREVENTS_NOTHING_ELSEWHERE),
        _ => {}
    }
    if let Some(warning) = started.warning {
        eprintln!("warning: {warning}");
    }
    Ok(())
}

/// `descant hook`: never fails, and prints nothing unless the agent is to be given something.
/// The waiter exits 2 with the wake's text on stderr, which Claude Code gives the session as a
/// new turn.
fn hook(agent: &str, event: &str, state_dir: &std::path::Path, wait: bool) -> ExitCode {
    let mut input = String::new();
    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).is_err() {
        return ExitCode::SUCCESS;
    }
    let state = StateDir::at(state_dir);
    if wait {
        if event != "Stop" {
            return ExitCode::SUCCESS;
        }
        return match descant_attended::wait(&state, agent, &input) {
            Some(wake) => {
                eprintln!("{wake}");
                ExitCode::from(2)
            }
            None => ExitCode::SUCCESS,
        };
    }
    if let Some(output) = descant_attended::hook(&state, agent, event, &input) {
        println!("{output}");
    }
    ExitCode::SUCCESS
}

/// `descant mcp` for a worker: the tools `tools` names, or a worker's four.
fn mcp_worker(
    state: StateDir,
    credential_file: std::path::PathBuf,
    tools: Option<&str>,
) -> Result<(), String> {
    let tools = match tools {
        Some(names) => Tool::parse_list(names).map_err(|e| format!("--tools: {e}"))?,
        None => Tool::BASE.to_vec(),
    };
    descant_mcp::run(state, credential_file, tools).map_err(|e| e.to_string())
}

fn run(command: Command) -> Result<(), String> {
    if let Command::Score {
        action: ScoreAction::Check { files },
    } = &command
    {
        return score_check(files);
    }
    let state = StateDir::from_env().map_err(|e| e.to_string())?;
    match command {
        Command::Score { .. } | Command::Hook { .. } | Command::PiFound { .. } => {
            unreachable!("answered before, without the state directory")
        }
        Command::Daemon { action } => match action {
            DaemonAction::Start => daemon::start(&state),
            DaemonAction::Stop => daemon::stop(&state),
            DaemonAction::Run => descant_daemon::run(&state).map_err(|e| e.to_string()),
            DaemonAction::Status => daemon::status(&state),
        },
        Command::Health => health::health(&state),
        Command::Setup(args) => setup::setup(&state, &args),
        Command::Mcp {
            credential_file: Some(credential_file),
            tools,
            ..
        } => mcp_worker(state, credential_file, tools.as_deref()),
        Command::Mcp { .. } => {
            descant_mcp::run_attended(state, &team::Founding).map_err(|e| e.to_string())
        }
        Command::Inbox => inbox(&state),
        Command::Assignment { action } => assignment::run(&state, action),
        Command::Verification { action } => assignment::verification(&state, action),
        Command::Team {
            action: TeamAction::Found { score, name },
        } => team::found(&state, &score, name),
        Command::Team {
            action: TeamAction::Close { team },
        } => team::close(&state, &team),
        Command::Status => status::status(&state),
        Command::View => view(&state),
        Command::Start {
            team,
            role,
            again,
            agent,
            model,
        } => start(
            &state,
            StartArgs {
                team,
                role,
                participant: again,
                agent,
                model,
            },
        ),
        Command::Stop { team, participant } => {
            let (mut client, credential) = daemon::as_human(&state)?;
            client
                .stop_worker(&credential, StopArgs { team, participant })
                .map_err(|e| e.to_string())?;
            println!("participant {participant} stopped");
            Ok(())
        }
        Command::Retry { team, participant } => {
            let (mut client, credential) = daemon::as_human(&state)?;
            let retried = client
                .retry_worker(&credential, StopArgs { team, participant })
                .map_err(|e| e.to_string())?;
            println!(
                "participant {participant} retried ({} since its last completed turn): its mail \
                 is offered again",
                retried.retries
            );
            Ok(())
        }
        Command::Send {
            team,
            to,
            client_id,
            kind,
            reply_to,
            body,
        } => {
            let (mut client, credential) = daemon::as_human(&state)?;
            let args = SendArgs {
                team,
                to,
                client_id,
                body: MailText::new(body),
                kind: kind.map(Into::into),
                reply_to,
            };
            let sent = client.send(&credential, args).map_err(|e| e.to_string())?;
            if sent.repeated {
                println!("mail {} (sent before with this client id)", sent.mail);
            } else {
                println!("mail {}", sent.mail);
            }
            Ok(())
        }
    }
}

/// `descant inbox`: the Human's mail, oldest first, each with its kind and reply when it has them.
fn inbox(state: &StateDir) -> Result<(), String> {
    let (mut client, credential) = daemon::as_human(state)?;
    let inbox = client.inbox(&credential).map_err(|e| e.to_string())?;
    if inbox.mails.is_empty() {
        println!("no mail");
    }
    for mail in inbox.mails {
        let reply = mail.reply_to.map(|r| format!(", reply to mail {r}"));
        // An alert is Descant's, about the worker that is its sender (CHG-001).
        let from = if mail.kind == Some(descant_protocol::MailKind::Alert) {
            format!(
                "an alert from Descant about participant {} ({})",
                mail.from, mail.from_role
            )
        } else {
            let kind = mail.kind.map(|k| format!(", {}", k.name()));
            format!(
                "from participant {} ({}){}",
                mail.from,
                mail.from_role,
                kind.unwrap_or_default()
            )
        };
        println!(
            "mail {} in team {}, {from}{}:",
            mail.mail,
            mail.team,
            reply.unwrap_or_default()
        );
        for line in mail.body.as_str().lines() {
            println!("  {line}");
        }
    }
    Ok(())
}

/// Runs the terminal view. Its output must be a terminal, checked before the daemon is asked
/// anything: a view drawn into a pipe or a file would be escape codes no one can read.
fn view(state: &StateDir) -> Result<(), String> {
    if !std::io::stdout().is_terminal() {
        return Err(
            "`descant view` needs a terminal; `descant status` prints the same facts once".into(),
        );
    }
    descant_tui::run(|| daemon::as_human(state))
}

/// Prints each file's findings as `path:line:column: message (valid: ...)`, or that it is
/// clean with its notes; fails when any file has a finding.
fn score_check(files: &[std::path::PathBuf]) -> Result<(), String> {
    let mut found = 0;
    for file in files {
        let shown = file.display();
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) => {
                println!("{shown}: cannot read: {e}");
                found += 1;
                continue;
            }
        };
        let files = team::prompt_files_beside(file, &text);
        match descant_score::check_with(&text, &files).map(|checked| checked.score) {
            Ok(score) => {
                let work = if score.has_work_rules() {
                    format!("; work rules, up to {} writers", score.max_writers())
                } else {
                    String::new()
                };
                println!(
                    "{shown}: ok ({} roles; the founder takes `{}`{work})",
                    score.roles().len(),
                    score.founder()
                );
                for note in descant_score::notes(&score) {
                    println!("{shown}: note: {note}");
                }
            }
            Err(findings) => {
                found += findings.len();
                print_findings(&shown.to_string(), &findings);
            }
        }
    }
    match found {
        0 => Ok(()),
        1 => Err("1 finding".into()),
        n => Err(format!("{n} findings")),
    }
}

/// Prints each finding as `path:line:column: message (valid: ...)`.
fn print_findings(path: &str, findings: &[descant_score::Finding]) {
    for finding in findings {
        println!("{path}:{finding}");
    }
}
