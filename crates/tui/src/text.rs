//! The words `descant status` and the view both give a team's work and its workers' levels in,
//! so the two cannot drift apart.

use std::fmt::Write as _;

use descant_domain::score::Isolation;
use descant_protocol::{AssignmentState, OpenAssignment, ParticipantState, TeamStatus, View};

/// A participant of `team` by id and role, as every line names one.
#[must_use]
pub fn who(team: &TeamStatus, id: u64) -> String {
    match team.participants.iter().find(|p| p.participant == id) {
        Some(p) if p.state == ParticipantState::Human => format!("{id} (the Human)"),
        Some(p) => format!("{id} ({})", p.role),
        None => id.to_string(),
    }
}

/// What a held worker's line adds: that it is held, and its retries (CHG-001).
#[must_use]
pub fn held(retries: u32) -> String {
    format!(
        "held after failed turns, retried {retries} time{}",
        if retries == 1 { "" } else { "s" }
    )
}

/// What each isolation level of a worker of an open team does not prevent, once per level, in
/// the order of [`Isolation::ALL`] (AC-010, AC-014).
#[must_use]
pub fn level_notes(teams: &[TeamStatus]) -> Vec<&'static str> {
    Isolation::ALL
        .into_iter()
        .filter(|level| {
            teams
                .iter()
                .filter(|team| !team.closed)
                .flat_map(|team| &team.participants)
                .any(|p| p.isolation.as_deref() == Some(level.name()))
        })
        .map(Isolation::does_not_prevent)
        .collect()
}

/// [`level_notes`] of a view's teams.
#[must_use]
pub fn view_level_notes(view: &View) -> Vec<&'static str> {
    level_notes(&view.teams)
}

/// The lines of a team's work: each open assignment, then its lease, latest candidate and
/// latest verification run, each indented under it. `None` for a conversation-only team, which
/// has no work (G-008).
#[must_use]
pub fn work_lines(team: &TeamStatus) -> Option<Vec<String>> {
    let work = team.work.as_ref()?;
    if work.assignments.is_empty() {
        return Some(vec!["no open assignment".to_owned()]);
    }
    let mut lines = Vec::new();
    for a in &work.assignments {
        assignment_lines(team, a, &mut lines);
    }
    Some(lines)
}

fn assignment_lines(team: &TeamStatus, a: &OpenAssignment, lines: &mut Vec<String>) {
    let assignee = a.assignee.map_or_else(|| "?".to_owned(), |p| who(team, p));
    let state = match a.state {
        AssignmentState::Created => "created, not dispatched".to_owned(),
        AssignmentState::Dispatched => format!("dispatched to {assignee}"),
        AssignmentState::HandedBack => format!("handed back by {assignee}"),
        AssignmentState::Accepted => "accepted".to_owned(),
        AssignmentState::Abandoned => "abandoned".to_owned(),
    };
    let writes = if a.writable { "writable" } else { "read-only" };
    lines.push(format!("assignment {}: {state}, {writes}", a.assignment));
    if let Some(lease) = &a.lease {
        lines.push(format!(
            "  lease {}: {}, held by {}, isolation {}",
            lease.lease,
            lease.state,
            who(team, lease.holder),
            lease.isolation
        ));
    }
    if let Some(c) = &a.candidate {
        let mut line = format!("  candidate {}: commit {}", c.candidate, c.commit);
        if c.outside > 0 {
            let _ = write!(
                line,
                "; {} path{} outside its scope",
                c.outside,
                if c.outside == 1 { "" } else { "s" }
            );
        }
        if c.contested > 0 {
            let _ = write!(
                line,
                "; {} contested: {}",
                c.contested,
                c.contested_paths.join(", ")
            );
            if usize::try_from(c.contested).is_ok_and(|n| n > c.contested_paths.len()) {
                line.push_str(" and more");
            }
        }
        lines.push(line);
    }
    if let Some(run) = &a.verification {
        let how = match (run.state.as_str(), run.exit_code, &run.detail) {
            (state, Some(code), _) if state == "passed" || state == "failed" => {
                format!("{state}, exit {code}")
            }
            (state, _, Some(detail)) => format!("{state}: {detail}"),
            (state, ..) => state.to_owned(),
        };
        lines.push(format!(
            "  verification {} of commit {}: {how}",
            run.run, run.commit
        ));
    }
}
