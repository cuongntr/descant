//! `descant assignment create|dispatch|list|show`: the work methods for the Human's participant
//! (FEAT-004 design, "Tools and commands").

use std::fmt::Write as _;

use clap::Subcommand;
use descant_protocol::{
    AssignmentState, AssignmentStatus, AssignmentsArgs, CreateAssignmentArgs, DispatchArgs,
    MailText, StateDir,
};

use crate::daemon;

#[derive(Debug, Subcommand)]
pub(crate) enum Action {
    /// Create an assignment, as the Human's role in the team's score allows: what it asks for,
    /// at a base commit of the team's repository.
    Create {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The commit it starts from: any revision Git resolves in the team's repository.
        #[arg(long, default_value = "HEAD")]
        base: String,
        /// Its assignee writes commits within `--scope`; without it, the assignment is read-only.
        #[arg(long)]
        writable: bool,
        /// A path a writable assignment may change, relative to the repository's top, `.` for
        /// all; give it once for each path.
        #[arg(long, requires = "writable")]
        scope: Vec<String>,
        /// What it asks for, in words.
        outcome: String,
    },
    /// Dispatch a created assignment to a participant, who is mailed a notice of kind `task`.
    Dispatch {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The assignee: a participant id or a role name that one participant holds.
        #[arg(long)]
        to: String,
        /// The assignment's id.
        assignment: u64,
    },
    /// List the team's assignments not yet final, newest first.
    List {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// With accepted and abandoned assignments too.
        #[arg(long)]
        all: bool,
    },
    /// Show one assignment with its history: every event with who acted and when.
    Show {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The assignment's id.
        assignment: u64,
    },
}

pub(crate) fn run(state: &StateDir, action: Action) -> Result<(), String> {
    let (mut client, credential) = daemon::as_human(state)?;
    match action {
        Action::Create {
            team,
            base,
            writable,
            scope,
            outcome,
        } => {
            let created = client
                .create_assignment(
                    &credential,
                    CreateAssignmentArgs {
                        team,
                        outcome: MailText::new(outcome),
                        base,
                        writable,
                        scope,
                    },
                )
                .map_err(|e| e.to_string())?;
            println!("assignment {}, base {}", created.assignment, created.base);
        }
        Action::Dispatch {
            team,
            to,
            assignment,
        } => {
            let dispatched = client
                .dispatch(
                    &credential,
                    DispatchArgs {
                        team,
                        assignment,
                        to,
                    },
                )
                .map_err(|e| e.to_string())?;
            let notice = dispatched
                .notice
                .map_or_else(String::new, |m| format!(", notice mail {m}"));
            println!(
                "assignment {} dispatched to participant {}{notice}",
                dispatched.assignment, dispatched.to
            );
        }
        Action::List { team, all } => {
            let listed = client
                .assignments(
                    &credential,
                    AssignmentsArgs {
                        team,
                        assignment: None,
                        all,
                    },
                )
                .map_err(|e| e.to_string())?;
            if listed.assignments.is_empty() {
                println!("no assignments");
            }
            for a in &listed.assignments {
                println!("{}", line(a));
            }
        }
        Action::Show { team, assignment } => {
            let shown = client
                .assignments(
                    &credential,
                    AssignmentsArgs {
                        team,
                        assignment: Some(assignment),
                        all: true,
                    },
                )
                .map_err(|e| e.to_string())?;
            for a in &shown.assignments {
                print!("{}", show(a, crate::status::now()));
            }
        }
    }
    Ok(())
}

fn state_name(state: AssignmentState) -> &'static str {
    match state {
        AssignmentState::Created => "created",
        AssignmentState::Dispatched => "dispatched",
        AssignmentState::HandedBack => "handed back",
        AssignmentState::Accepted => "accepted",
        AssignmentState::Abandoned => "abandoned",
    }
}

/// One assignment on one line: its id, state, kind, who holds it, and the first line of what it
/// asks for.
fn line(a: &AssignmentStatus) -> String {
    let kind = if a.writable {
        format!("writable in {}", a.scope.join(", "))
    } else {
        "read-only".to_owned()
    };
    let assignee = a
        .assignee
        .map_or_else(String::new, |p| format!(", assignee {p}"));
    let first = a.outcome.as_str().lines().next().unwrap_or_default();
    format!(
        "assignment {} {} ({kind}{assignee}): {first}",
        a.assignment,
        state_name(a.state)
    )
}

/// One assignment whole, with its history; `now` in seconds since the Unix epoch, for each
/// event's age.
fn show(a: &AssignmentStatus, now: i64) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}", line(a));
    let _ = writeln!(
        out,
        "  base {}, created by participant {}",
        a.base, a.creator
    );
    if let Some(dispatcher) = a.dispatcher {
        let _ = writeln!(out, "  dispatched by participant {dispatcher}");
    }
    let _ = writeln!(out, "  outcome:");
    for text in a.outcome.as_str().lines() {
        let _ = writeln!(out, "    {text}");
    }
    let _ = writeln!(out, "  history:");
    for e in &a.history {
        let by = e
            .actor
            .map_or_else(|| "Descant".to_owned(), |p| format!("participant {p}"));
        let _ = writeln!(
            out,
            "    event {}, {}s ago: {} by {by} {}",
            e.event,
            (now - e.at).max(0),
            e.kind,
            e.details.as_str()
        );
    }
    out
}
