//! `descant status`: each open team's participants, mail not yet acknowledged, waiting view and
//! latest refusals, as the daemon answers them; a closed team by its name alone.

use std::fmt::Write as _;

use descant_protocol::{
    MailKind, MailState, ParticipantState, StateDir, Status, TeamStatus, WaitingSubject,
};

use crate::daemon;

/// What isolation level `none` does not prevent, in the words `start` and `status` use
/// (REQ-028, AC-014).
pub(crate) const NONE_PREVENTS_NOTHING: &str = "isolation `none` prevents nothing: the worker \
    can read and write anywhere you can, as you";

/// What isolation level `worktree` does not prevent, in the words `start` uses (FEAT-004
/// design, "Security"; AC-010).
pub(crate) const WORKTREE_PREVENTS_NOTHING_ELSEWHERE: &str = "isolation `worktree` contains \
    nothing: the writer works in a copy of its own but can write anywhere you can, the \
    team's repository and other copies included; a lease and a scope prevent collisions between \
    cooperating writers, and the checks at handback detect what a writer changed in its own \
    copy, not elsewhere";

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
    let mut isolation_none = false;
    for team in &status.teams {
        if team.closed {
            let _ = writeln!(out, "team {} (score {}): closed", team.name, team.score);
            continue;
        }
        isolation_none |= team
            .participants
            .iter()
            .any(|p| p.isolation.as_deref() == Some("none"));
        render_team(&mut out, team, now);
    }
    if isolation_none {
        let _ = writeln!(out, "\n{NONE_PREVENTS_NOTHING}.");
    }
    out
}

fn render_team(out: &mut String, team: &TeamStatus, now: i64) {
    let _ = writeln!(out, "team {} (score {})", team.name, team.score);
    let who = |id: u64| -> String {
        match team.participants.iter().find(|p| p.participant == id) {
            Some(p) if p.state == ParticipantState::Human => format!("{id} (the Human)"),
            Some(p) => format!("{id} ({})", p.role),
            None => id.to_string(),
        }
    };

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
            let _ = write!(out, ", started by {}", who(starter));
        }
        out.push('\n');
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
    use descant_protocol::{MailStatus, ParticipantStatus, RefusalEntry, WaitingEntry};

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
                },
                ParticipantStatus {
                    participant: 2,
                    role: "member".into(),
                    state: ParticipantState::Stopped,
                    agent: Some("pi".into()),
                    isolation: Some("none".into()),
                    started_by: Some(1),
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
            NONE_PREVENTS_NOTHING,
        ] {
            assert!(text.contains(expected), "{expected:?} not in\n{text}");
        }
    }
}
