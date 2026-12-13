//! `descant status`: each open team's participants, mail not yet acknowledged, waiting view and
//! latest refusals, as the daemon answers them; a closed team by its name alone.

use std::fmt::Write as _;

use descant_protocol::{
    MailKind, MailState, ParticipantState, StateDir, Status, TeamStatus, WaitingSubject,
};

use descant_tui::text::{self, who};

use crate::daemon;

pub(crate) fn status(state: &StateDir) -> Result<(), String> {
    let (mut client, credential) = daemon::as_human(state)?;
    let status = client.status(&credential).map_err(|e| e.to_string())?;
    print!("{}", render(&status, now()));
    Ok(())
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// The status as text; `now` in seconds since the Unix epoch, for the refusals' age.
pub(crate) fn render(status: &Status, now: i64) -> String {
    let mut out = String::new();
    if status.teams.is_empty() {
        out.push_str("no teams; found one with `descant team found <score>`\n");
    }
    for team in &status.teams {
        if team.closed {
            let _ = writeln!(out, "team {} (score {}): closed", team.name, team.score);
            continue;
        }
        render_team(&mut out, team, now);
    }
    // What each level of a worker shown does not prevent (AC-010, AC-014).
    for note in text::level_notes(&status.teams) {
        let _ = writeln!(out, "\n{note}.");
    }
    out
}

/// Each participant with its role; each worker with its agent, state, isolation level (AC-010,
/// AC-014), starter, and its retries when it is held after failed turns.
fn render_participants(out: &mut String, team: &TeamStatus) {
    out.push_str("  participants:\n");
    for p in &team.participants {
        let _ = write!(out, "    {} {}", p.participant, p.role);
        let state = match p.state {
            ParticipantState::Human => {
                out.push_str(": the Human\n");
                continue;
            }
            ParticipantState::Running => "running",
            ParticipantState::Stopped => "stopped",
            ParticipantState::Unconfirmed => "stop unconfirmed",
        };
        let _ = write!(
            out,
            ": {}, {state}, isolation {}",
            p.agent.as_deref().unwrap_or("unknown agent"),
            p.isolation.as_deref().unwrap_or("unknown"),
        );
        if let Some(starter) = p.started_by {
            let _ = write!(out, ", started by {}", who(team, starter));
        }
        if let Some(retries) = p.held {
            let _ = write!(out, ", {}", text::held(retries));
        }
        out.push('\n');
    }
}

fn render_team(out: &mut String, team: &TeamStatus, now: i64) {
    let _ = writeln!(out, "team {} (score {})", team.name, team.score);
    let who = |id: u64| who(team, id);

    render_participants(out, team);

    // A conversation-only team has no work, and no line of it (G-008).
    if let Some(work) = text::work_lines(team) {
        out.push_str("  open assignments:\n");
        for line in work {
            let _ = writeln!(out, "    {line}");
        }
    }

    if team.mail.is_empty() {
        out.push_str("  mail: all acknowledged\n");
    } else {
        out.push_str("  mail not acknowledged:\n");
        for m in &team.mail {
            let state = match m.state {
                MailState::Recorded => "recorded",
                MailState::Offered => "offered",
                MailState::Acknowledged => "acknowledged",
            };
            // An alert is Descant's, about the worker that is its sender (CHG-001).
            let alert = m.kind == Some(MailKind::Alert);
            let from = if alert {
                format!("Descant about {}", who(m.from))
            } else {
                who(m.from)
            };
            let _ = write!(out, "    mail {}: {from} -> {}, {state}", m.mail, who(m.to));
            if let Some(kind) = m.kind {
                let _ = write!(out, ", {}", kind.name());
            }
            if let Some(reply_to) = m.reply_to {
                let _ = write!(out, ", reply to mail {reply_to}");
            }
            if m.redelivered {
                out.push_str(", redelivered");
            }
            out.push('\n');
        }
    }

    if team.older_human_mail {
        out.push_str("    and older mail to you, unread: `descant inbox` shows it all\n");
    }

    if team.waiting.is_empty() {
        out.push_str("  waiting: nothing\n");
    } else {
        out.push_str("  waiting:\n");
        for item in &team.waiting {
            let what = match (item.subject, item.mail, item.worker) {
                (WaitingSubject::Mail, Some(mail), _) => format!("mail {mail}"),
                (WaitingSubject::Worker, _, Some(worker)) => format!("worker {}", who(worker)),
                (WaitingSubject::Assignment, ..) => match (item.assignment, item.lease) {
                    (Some(a), Some(lease)) => format!("assignment {a} (lease {lease})"),
                    (a, _) => format!("assignment {}", a.unwrap_or_default()),
                },
                (WaitingSubject::Lease, ..) => match (item.lease, item.assignment) {
                    (Some(lease), Some(a)) => format!("lease {lease} (assignment {a})"),
                    (lease, _) => format!("lease {}", lease.unwrap_or_default()),
                },
                (WaitingSubject::Mail | WaitingSubject::Worker, ..) => "?".to_owned(),
            };
            let party = match (item.party, &item.right) {
                (Some(p), _) => who(p),
                (None, Some(right)) => roles_with(right, &item.roles),
                (None, None) => "Descant".to_owned(),
            };
            let _ = writeln!(out, "    {what}: {}; acting: {party}", item.detail);
        }
    }

    if !team.refusals.is_empty() {
        out.push_str("  latest refusals, newest first:\n");
        for r in &team.refusals {
            let by = r
                .participant
                .map_or_else(String::new, |p| format!(" {}", who(p)));
            let _ = writeln!(out, "    {}s ago{by}: {}", (now - r.at).max(0), r.detail);
        }
    }
}

/// Who must act where a work right says: the roles with it.
fn roles_with(right: &str, roles: &[String]) -> String {
    if roles.is_empty() {
        format!("a role with `{right}`")
    } else {
        format!("a role with `{right}` ({})", roles.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use descant_domain::score::Isolation;
    use descant_protocol::{
        AssignmentState, CandidateStatus, LeaseStatus, MailStatus, OpenAssignment,
        ParticipantStatus, RefusalEntry, TeamWork, VerificationRun, WaitingEntry,
    };

    use super::*;

    #[test]
    // One status whole, item by item: it reads best in one piece.
    #[allow(clippy::too_many_lines)]
    fn a_team_shows_each_participant_mail_waiting_item_and_refusal() {
        let team = TeamStatus {
            name: "council".into(),
            score: "council".into(),
            closed: false,
            older_human_mail: false,
            participants: vec![
                ParticipantStatus {
                    participant: 1,
                    role: "chair".into(),
                    state: ParticipantState::Human,
                    agent: None,
                    isolation: None,
                    started_by: None,
                    held: None,
                },
                ParticipantStatus {
                    participant: 2,
                    role: "member".into(),
                    state: ParticipantState::Stopped,
                    agent: Some("pi".into()),
                    isolation: Some("none".into()),
                    started_by: Some(1),
                    held: None,
                },
            ],
            mail: vec![
                MailStatus {
                    mail: 7,
                    from: 1,
                    to: 2,
                    state: MailState::Recorded,
                    redelivered: true,
                    kind: Some(MailKind::Note),
                    reply_to: Some(5),
                },
                MailStatus {
                    mail: 8,
                    from: 2,
                    to: 1,
                    state: MailState::Recorded,
                    redelivered: false,
                    kind: Some(MailKind::Alert),
                    reply_to: None,
                },
            ],
            refusals: vec![RefusalEntry {
                participant: Some(2),
                detail: "route_not_allowed: send: the score does not let role `member` message \
                         role `x`"
                    .into(),
                at: 90,
            }],
            waiting: vec![
                WaitingEntry {
                    subject: WaitingSubject::Mail,
                    mail: Some(7),
                    worker: None,
                    assignment: None,
                    lease: None,
                    reason: "recipient_stopped".into(),
                    detail: "its recipient is stopped".into(),
                    party: Some(1),
                    right: None,
                    roles: Vec::new(),
                },
                WaitingEntry {
                    subject: WaitingSubject::Assignment,
                    mail: None,
                    worker: None,
                    assignment: Some(4),
                    lease: Some(3),
                    reason: "holder_stopped".into(),
                    detail: "its assignee has stopped".into(),
                    party: None,
                    right: Some("dispatch".into()),
                    roles: vec!["chair".into()],
                },
                WaitingEntry {
                    subject: WaitingSubject::Lease,
                    mail: None,
                    worker: None,
                    assignment: Some(5),
                    lease: Some(6),
                    reason: "dispatching".into(),
                    detail: "dispatching".into(),
                    party: None,
                    right: None,
                    roles: Vec::new(),
                },
            ],
            work: None,
        };
        let closed = TeamStatus {
            name: "old".into(),
            score: "slp".into(),
            closed: true,
            older_human_mail: false,
            participants: Vec::new(),
            mail: Vec::new(),
            refusals: Vec::new(),
            waiting: Vec::new(),
            work: None,
        };
        let text = render(
            &Status {
                teams: vec![team, closed],
            },
            100,
        );
        for expected in [
            "team council (score council)",
            "    1 chair: the Human",
            "    2 member: pi, stopped, isolation none, started by 1 (the Human)",
            "    mail 7: 1 (the Human) -> 2 (member), recorded, note, reply to mail 5, redelivered",
            "    mail 7: its recipient is stopped; acting: 1 (the Human)",
            "    assignment 4 (lease 3): its assignee has stopped; acting: a role with `dispatch` \
             (chair)",
            "    lease 6 (assignment 5): dispatching; acting: Descant",
            // An alert is Descant's, about the worker that is its sender.
            "    mail 8: Descant about 2 (member) -> 1 (the Human), recorded, alert",
            "    10s ago 2 (member): route_not_allowed: send:",
            "team old (score slp): closed",
            Isolation::None.does_not_prevent(),
        ] {
            assert!(text.contains(expected), "{expected:?} not in\n{text}");
        }
    }

    /// A conversation-only team shows no work concept (G-008).
    #[test]
    fn a_conversation_only_team_shows_no_work() {
        let team = TeamStatus {
            name: "council".into(),
            score: "council".into(),
            closed: false,
            older_human_mail: false,
            participants: vec![ParticipantStatus {
                participant: 2,
                role: "member".into(),
                state: ParticipantState::Running,
                agent: Some("pi".into()),
                isolation: Some("none".into()),
                started_by: None,
                held: None,
            }],
            mail: Vec::new(),
            refusals: Vec::new(),
            waiting: Vec::new(),
            work: None,
        };
        let text = render(&Status { teams: vec![team] }, 0);
        for word in [
            "assignment",
            "lease",
            "candidate",
            "verification",
            "repository",
            "worktree",
            "writer",
        ] {
            assert!(!text.contains(word), "{word:?} in\n{text}");
        }
    }

    /// A team with work rules: its open assignments with lease, candidate and verification
    /// and their commits, a held worker with its retries, and what `worktree` does not prevent,
    /// never called containment (AC-010).
    #[test]
    fn a_team_with_work_shows_its_assignments_and_its_writers_level() {
        let commit = "0123456789abcdef0123456789abcdef01234567".to_owned();
        let team = TeamStatus {
            name: "crew".into(),
            score: "slp".into(),
            closed: false,
            older_human_mail: false,
            participants: vec![ParticipantStatus {
                participant: 2,
                role: "writer".into(),
                state: ParticipantState::Running,
                agent: Some("codex".into()),
                isolation: Some("worktree".into()),
                started_by: None,
                held: Some(1),
            }],
            mail: Vec::new(),
            refusals: Vec::new(),
            waiting: Vec::new(),
            work: Some(TeamWork {
                assignments: vec![
                    OpenAssignment {
                        assignment: 4,
                        state: AssignmentState::Dispatched,
                        writable: true,
                        assignee: Some(2),
                        lease: Some(LeaseStatus {
                            lease: 3,
                            state: "live".into(),
                            holder: 2,
                            isolation: "worktree".into(),
                        }),
                        candidate: None,
                        verification: None,
                    },
                    OpenAssignment {
                        assignment: 5,
                        state: AssignmentState::HandedBack,
                        writable: true,
                        assignee: Some(2),
                        lease: None,
                        candidate: Some(CandidateStatus {
                            candidate: 1,
                            commit: commit.clone(),
                            outside: 1,
                            contested: 1,
                            contested_paths: vec!["README.md".into()],
                        }),
                        verification: Some(VerificationRun {
                            run: 9,
                            assignment: 5,
                            commit: commit.clone(),
                            state: "failed".into(),
                            exit_code: Some(1),
                            keep_ignored: Some(false),
                            detail: None,
                            log: None,
                        }),
                    },
                ],
            }),
        };
        let text = render(&Status { teams: vec![team] }, 0);
        for expected in [
            "    2 writer: codex, running, isolation worktree, held after failed turns, retried 1 \
             time\n",
            "  open assignments:\n    assignment 4: dispatched to 2 (writer), writable\n",
            "      lease 3: live, held by 2 (writer), isolation worktree\n",
            "    assignment 5: handed back by 2 (writer), writable\n",
            &format!(
                "      candidate 1: commit {commit}; 1 path outside its scope; 1 contested: \
                 README.md\n"
            ),
            &format!("      verification 9 of commit {commit}: failed, exit 1\n"),
            Isolation::Worktree.does_not_prevent(),
        ] {
            assert!(text.contains(expected), "{expected:?} not in\n{text}");
        }
        assert!(!text.contains("isolation `none`"), "{text}");
        for word in ["containment", "contained", "sandbox", "isolated"] {
            assert!(!text.to_lowercase().contains(word), "{word:?} in\n{text}");
        }
    }

    /// AC-018: a status of the size 100,000 mails and 5,000 assignments give (250 open
    /// assignments, each handed back with a candidate and a run, a waiting item for each, 21
    /// mails not acknowledged) renders well within the 100 ms the daemon's test leaves of
    /// 500 ms.
    #[test]
    fn ac_018_a_status_of_a_long_history_renders_quickly() {
        let commit = "0123456789abcdef0123456789abcdef01234567".to_owned();
        let team = TeamStatus {
            name: "crew".into(),
            score: "slp".into(),
            closed: false,
            older_human_mail: true,
            participants: vec![ParticipantStatus {
                participant: 2,
                role: "writer".into(),
                state: ParticipantState::Running,
                agent: Some("codex".into()),
                isolation: Some("worktree".into()),
                started_by: None,
                held: None,
            }],
            mail: (1..=21)
                .map(|m| MailStatus {
                    mail: m,
                    from: 2,
                    to: 1,
                    state: MailState::Recorded,
                    redelivered: false,
                    kind: Some(MailKind::Handback),
                    reply_to: None,
                })
                .collect(),
            refusals: Vec::new(),
            waiting: (1..=250)
                .map(|a| WaitingEntry {
                    subject: WaitingSubject::Assignment,
                    mail: None,
                    worker: None,
                    assignment: Some(a),
                    lease: None,
                    reason: "to_be_decided".into(),
                    detail: "handed back, to be decided".into(),
                    party: None,
                    right: Some("decide".into()),
                    roles: vec!["lead".into()],
                })
                .collect(),
            work: Some(TeamWork {
                assignments: (1..=250)
                    .map(|a| OpenAssignment {
                        assignment: a,
                        state: AssignmentState::HandedBack,
                        writable: true,
                        assignee: Some(2),
                        lease: None,
                        candidate: Some(CandidateStatus {
                            candidate: 1,
                            commit: commit.clone(),
                            outside: 1,
                            contested: 1,
                            contested_paths: vec!["shared".into()],
                        }),
                        verification: Some(VerificationRun {
                            run: a,
                            assignment: a,
                            commit: commit.clone(),
                            state: "passed".into(),
                            exit_code: Some(0),
                            keep_ignored: Some(false),
                            detail: None,
                            log: None,
                        }),
                    })
                    .collect(),
            }),
        };
        let status = Status { teams: vec![team] };
        let mut took = Vec::new();
        for _ in 0..10 {
            let started = std::time::Instant::now();
            let text = render(&status, 0);
            took.push(started.elapsed());
            assert_eq!(text.matches("  verification ").count(), 250);
        }
        eprintln!("AC-018 (FEAT-004): status rendered in {took:?}");
        let slowest = took.iter().max().unwrap();
        assert!(*slowest < std::time::Duration::from_millis(100), "{took:?}");
    }
}
