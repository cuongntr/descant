//! `descant assignment create|dispatch|answer|verify|decide|abandon|reclaim|list|show` and `descant
//! verification log`: the work methods for the Human's participant (FEAT-004 design, "Tools
//! and commands").

use std::fmt::Write as _;

use clap::{Subcommand, ValueEnum};
use descant_protocol::{
    AbandonArgs, AssignmentState, AssignmentStatus, AssignmentText, AssignmentsArgs,
    CreateAssignmentArgs, DecideArgs, DecisionKind, DispatchArgs, MailText, ReclaimArgs, StateDir,
    Transitioned, VerificationRun, VerifyArgs,
};

use descant_client::Client;
use descant_protocol::Credential;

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
    /// Answer a question on a dispatched assignment, as the Human's role allows: its assignee
    /// is mailed the answer.
    Answer {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The assignment's id.
        assignment: u64,
        /// The answer, in words.
        text: String,
    },
    /// Have Descant run the verification of a handed-back assignment's latest candidate, as the
    /// Human's role allows: the command `.descant/verification.toml` names at the assignment's
    /// base, run in Descant's own copy at the candidate. The result comes as a notice.
    Verify {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The assignment's id.
        assignment: u64,
    },
    /// Decide on a handed-back assignment, as the Human's role allows: accept it, send it back
    /// with a reason to be done again, or abandon it with a reason. Its assignee and dispatcher
    /// are mailed a notice. Accepting records the decision only: no branch, index or working
    /// tree changes.
    Decide {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// Why, in words: needed to send back or abandon, and with `--override`.
        #[arg(long)]
        reason: Option<String>,
        /// To accept a writable assignment: the number of its latest candidate.
        #[arg(long)]
        candidate: Option<u32>,
        /// Accept although the candidate has contested paths or lacks a passed verification the
        /// Human's role requires, for `--reason`.
        #[arg(long = "override", requires = "reason")]
        override_: bool,
        /// The assignment's id.
        assignment: u64,
        /// What is decided.
        decision: Decision,
    },
    /// Abandon a created or dispatched assignment, with a reason: one the Human created, or any
    /// when the Human's role may decide. Its assignee and dispatcher are mailed a notice.
    Abandon {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
        /// The assignment's id.
        assignment: u64,
        /// Why, in words.
        reason: String,
    },
    /// Reclaim a dispatched assignment whose assignee is a worker that has stopped, as the
    /// Human's role allows: its lease is taken back, so the old holder's handback is refused,
    /// and the assignment is created again, to be dispatched. A worker that runs is refused:
    /// stop it first. Its assignee and dispatcher are mailed a notice.
    Reclaim {
        /// The team; may be left out when exactly one team is open.
        #[arg(long)]
        team: Option<String>,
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

/// `descant verification`.
#[derive(Debug, Clone, Copy, Subcommand)]
pub(crate) enum VerificationAction {
    /// Print a verification run's result, with the commit it ran on, then its log: the
    /// command's output, kept in the state directory for the Human alone.
    Log {
        /// The run's id, as `verify` and its notice name it.
        run: u64,
    },
}

/// A decision on a handed-back assignment.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum Decision {
    /// Accept what was handed back.
    Accept,
    /// Return it to its assignee, to be done again.
    SendBack,
    /// End it.
    Abandon,
}

impl From<Decision> for DecisionKind {
    fn from(decision: Decision) -> Self {
        match decision {
            Decision::Accept => Self::Accept,
            Decision::SendBack => Self::SendBack,
            Decision::Abandon => Self::Abandon,
        }
    }
}

/// What a transition did, on one line.
fn transitioned(done: &Transitioned) -> String {
    let notices: Vec<String> = done
        .notices
        .iter()
        .map(|n| format!("mail {} to participant {}", n.mail, n.to))
        .collect();
    let notices = if notices.is_empty() {
        "no notice".to_owned()
    } else {
        format!("notices: {}", notices.join(", "))
    };
    let candidate = done
        .candidate
        .map_or_else(String::new, |n| format!(", candidate {n}"));
    format!(
        "assignment {} {}{candidate}, event {}; {notices}",
        done.assignment,
        state_name(done.state),
        done.event
    )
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
        Action::Verify { team, assignment } => {
            let queued = client
                .verify(&credential, VerifyArgs { team, assignment })
                .map_err(|e| e.to_string())?;
            println!(
                "verification run {} of assignment {} queued, on commit {}; the result comes as \
                 a notice",
                queued.run, queued.assignment, queued.commit
            );
        }
        action @ (Action::Answer { .. }
        | Action::Decide { .. }
        | Action::Abandon { .. }
        | Action::Reclaim { .. }) => {
            let done = transition(&mut client, &credential, action)?;
            println!("{}", transitioned(&done));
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

/// `answer`, `decide`, `abandon` or `reclaim`, as the Human.
fn transition(
    client: &mut Client,
    credential: &Credential,
    action: Action,
) -> Result<Transitioned, String> {
    Ok(match action {
        Action::Answer {
            team,
            assignment,
            text,
        } => client
            .answer(
                credential,
                AssignmentText {
                    team,
                    assignment,
                    text: MailText::new(text),
                },
            )
            .map_err(|e| e.to_string())?,
        Action::Decide {
            team,
            reason,
            candidate,
            override_,
            assignment,
            decision,
        } => client
            .decide(
                credential,
                DecideArgs {
                    team,
                    assignment,
                    decision: decision.into(),
                    reason: reason.map(MailText::new),
                    candidate,
                    override_,
                },
            )
            .map_err(|e| e.to_string())?,
        Action::Abandon {
            team,
            assignment,
            reason,
        } => client
            .abandon(
                credential,
                AbandonArgs {
                    team,
                    assignment,
                    reason: MailText::new(reason),
                },
            )
            .map_err(|e| e.to_string())?,
        Action::Reclaim { team, assignment } => client
            .reclaim(credential, ReclaimArgs { team, assignment })
            .map_err(|e| e.to_string())?,
        Action::Create { .. }
        | Action::Dispatch { .. }
        | Action::Verify { .. }
        | Action::List { .. }
        | Action::Show { .. } => unreachable!("only the transitions on one assignment come here"),
    })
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
    if !a.verifications.is_empty() {
        let _ = writeln!(out, "  verifications:");
        for run in &a.verifications {
            let _ = writeln!(out, "    {}", run_line(run));
        }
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

/// A run on one line: its result is never shown without its commit (AC-005).
fn run_line(run: &VerificationRun) -> String {
    let mut text = format!("run {} on commit {}: {}", run.run, run.commit, run.state);
    if let Some(code) = run.exit_code {
        let _ = write!(text, ", exit code {code}");
    }
    if let Some(keep) = run.keep_ignored {
        let _ = write!(
            text,
            ", {}",
            if keep {
                "ignored files kept"
            } else {
                "ignored files removed"
            }
        );
    }
    if let Some(detail) = &run.detail {
        let _ = write!(text, " ({detail})");
    }
    text
}

/// `descant verification log <run>`: the run's result with its commit, then its log, as the
/// Human only may read it.
pub(crate) fn verification(state: &StateDir, action: VerificationAction) -> Result<(), String> {
    let VerificationAction::Log { run } = action;
    let (mut client, credential) = daemon::as_human(state)?;
    let found = client
        .verification_log(&credential, run)
        .map_err(|e| e.to_string())?;
    println!("{}", run_line(&found));
    // The log is in the state directory, which is the Human's: read from where this state
    // directory keeps it, not from a path the answer names.
    let path = state.verification_log(found.run);
    let mut file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("(no log: the run has not started its command, or never did)");
            return Ok(());
        }
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    println!("--- log ---");
    let mut out = std::io::stdout().lock();
    std::io::copy(&mut file, &mut out).map_err(|e| format!("printing {}: {e}", path.display()))?;
    Ok(())
}
