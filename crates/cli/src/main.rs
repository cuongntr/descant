//! The `descant` binary: argument parsing and wiring only. Subcommands arrive with the work
//! packages that need them.

mod daemon;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use descant_client::{Client, read_credential};
use descant_protocol::{MailText, SendArgs, StateDir};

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
        /// The mail's text.
        body: String,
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
    match run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("descant: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(), String> {
    let state = StateDir::from_env().map_err(|e| e.to_string())?;
    match command {
        Command::Daemon { action } => match action {
            DaemonAction::Start => daemon::start(&state),
            DaemonAction::Stop => daemon::stop(&state),
            DaemonAction::Run => descant_daemon::run(&state).map_err(|e| e.to_string()),
            DaemonAction::Status => daemon::status(&state),
        },
        Command::Send {
            team,
            to,
            client_id,
            body,
        } => {
            let mut client = Client::connect(&state, "cli").map_err(|e| e.to_string())?;
            let credential =
                read_credential(&state.human_credential()).map_err(|e| e.to_string())?;
            let args = SendArgs {
                team,
                to,
                client_id,
                body: MailText::new(body),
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
