//! Drawing one frame: a pure function of the daemon's answer and the view's state, so tests can
//! draw into `ratatui::backend::TestBackend` and read the buffer.

use std::fmt::Write as _;

use descant_protocol::{MailKind, MailState, ParticipantState, TeamStatus, View, WaitingSubject};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use crate::Ui;
use crate::text::{self, who};

/// The keys, on the first line.
const KEYS: &str = "descant view   q: quit   Up/Down, j/k: team   Page Down/Up: older/newer mail";

/// The most lines the waiting view and the refusals each take; the mail takes the rest.
const MOST_LINES: usize = 8;

/// The most lines a team's work takes: a few assignments, each with its lease, candidate and
/// verification.
const MOST_WORK_LINES: usize = 12;

/// Draws the view: the keys, every team, then the chosen team's participants, waiting view,
/// latest refusals and a page of its mail; at the bottom, what went wrong with the last call.
/// `now` is in seconds since the Unix epoch, for the refusals' age.
pub fn draw(frame: &mut Frame, view: &View, ui: &Ui, now: i64) {
    // At the bottom: what went wrong with the last call, or what each level of a worker shown
    // does not prevent (AC-010, AC-014), wrapped to the width.
    let footer_lines: Vec<Line> = match &ui.error {
        Some(error) => vec![
            Line::from(format!("the daemon: {error}"))
                .style(Style::new().add_modifier(Modifier::REVERSED)),
        ],
        None => text::view_level_notes(view)
            .into_iter()
            .map(|note| Line::from(format!("{note}.")))
            .collect(),
    };
    let width = usize::from(frame.area().width.max(1));
    let footer_height: usize = footer_lines
        .iter()
        .map(|line| line.width().div_ceil(width).max(1))
        .sum();
    let [keys, teams, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(u16::try_from(footer_height.max(1)).unwrap_or(u16::MAX)),
    ])
    .areas(frame.area());
    frame.render_widget(
        Paragraph::new(KEYS).style(Style::new().add_modifier(Modifier::BOLD)),
        keys,
    );
    frame.render_widget(Paragraph::new(team_line(view, ui)), teams);

    match view.teams.get(ui.team) {
        None => frame.render_widget(
            Paragraph::new("no teams; found one with `descant team found <score>`"),
            body,
        ),
        Some(team) if team.closed => frame.render_widget(
            Paragraph::new(format!(
                "team {} (score {}) is closed",
                team.name, team.score
            )),
            body,
        ),
        Some(team) => draw_team(frame, body, team, view, ui, now),
    }

    frame.render_widget(
        Paragraph::new(footer_lines).wrap(Wrap { trim: false }),
        footer,
    );
}

/// Every team by name, the chosen one marked; a closed one says so.
fn team_line(view: &View, ui: &Ui) -> Line<'static> {
    let mut spans = vec![Span::raw("teams: ")];
    for (n, team) in view.teams.iter().enumerate() {
        let name = if team.closed {
            format!(" {} (closed) ", team.name)
        } else {
            format!(" {} ", team.name)
        };
        let style = if n == ui.team {
            Style::new().add_modifier(Modifier::REVERSED)
        } else {
            Style::new()
        };
        spans.push(Span::styled(name, style));
    }
    Line::from(spans)
}

/// The chosen open team, in boxes: participants, its work when it has work rules, waiting
/// view, refusals, and a page of mail, which takes the rest of the height. A conversation-only
/// team has no work box (G-008).
fn draw_team(frame: &mut Frame, area: Rect, team: &TeamStatus, view: &View, ui: &Ui, now: i64) {
    let participants = participant_lines(team);
    let work = work_lines(team);
    let waiting = waiting_lines(team);
    let refusals = refusal_lines(team, now);
    let (mail_title, mail) = mail_lines(team, view, ui);

    let height = |lines: &[Line]| u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
    let [
        participants_area,
        work_area,
        waiting_area,
        refusals_area,
        mail_area,
    ] = Layout::vertical([
        Constraint::Length(height(&participants)),
        Constraint::Length(work.as_deref().map_or(0, height)),
        Constraint::Length(height(&waiting)),
        Constraint::Length(height(&refusals)),
        Constraint::Min(3),
    ])
    .areas(area);
    let boxed = |lines: Vec<Line<'static>>, title: String| {
        Paragraph::new(lines).block(Block::bordered().title(title))
    };
    frame.render_widget(
        boxed(participants, format!("team {}: participants", team.name)),
        participants_area,
    );
    if let Some(work) = work {
        frame.render_widget(boxed(work, "open assignments".to_owned()), work_area);
    }
    frame.render_widget(
        boxed(waiting, "waiting, and who must act".to_owned()),
        waiting_area,
    );
    frame.render_widget(
        boxed(refusals, "latest refusals, newest first".to_owned()),
        refusals_area,
    );
    frame.render_widget(boxed(mail, mail_title), mail_area);
}

/// Each participant with its role; each worker with its agent, state, isolation level (AC-010,
/// AC-014), starter, and its retries when it is held after failed turns.
fn participant_lines(team: &TeamStatus) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for p in &team.participants {
        let state = match p.state {
            ParticipantState::Human => {
                lines.push(Line::from(format!(
                    "{} {}: the Human",
                    p.participant, p.role
                )));
                continue;
            }
            ParticipantState::Running => "running",
            ParticipantState::Stopped => "stopped",
            ParticipantState::Unconfirmed => "stop unconfirmed",
        };
        let mut line = format!(
            "{} {}: {}, {state}, isolation {}",
            p.participant,
            p.role,
            p.agent.as_deref().unwrap_or("unknown agent"),
            p.isolation.as_deref().unwrap_or("unknown"),
        );
        if let Some(starter) = p.started_by {
            let _ = write!(line, ", started by {}", who(team, starter));
        }
        if let Some(retries) = p.held {
            let _ = write!(line, ", {}", text::held(retries));
        }
        lines.push(Line::from(line));
    }
    lines
}

/// A team's open assignments, with what each holds; `None` for a conversation-only team. Past
/// [`MOST_WORK_LINES`], a last line points to the full list.
fn work_lines(team: &TeamStatus) -> Option<Vec<Line<'static>>> {
    let lines = text::work_lines(team)?;
    if lines.len() <= MOST_WORK_LINES {
        return Some(lines.into_iter().map(Line::from).collect());
    }
    let mut shown: Vec<Line> = lines
        .into_iter()
        .take(MOST_WORK_LINES - 1)
        .map(Line::from)
        .collect();
    shown.push(Line::from(
        "and more: `descant assignment list` shows every one",
    ));
    Some(shown)
}

/// The waiting view: what waits, why, and who must act.
fn waiting_lines(team: &TeamStatus) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = team
        .waiting
        .iter()
        .map(|item| {
            let what = match (item.subject, item.mail, item.worker) {
                (WaitingSubject::Mail, Some(mail), _) => format!("mail {mail}"),
                (WaitingSubject::Worker, _, Some(worker)) => {
                    format!("worker {}", who(team, worker))
                }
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
                (Some(p), _) => who(team, p),
                (None, Some(right)) if item.roles.is_empty() => format!("a role with `{right}`"),
                (None, Some(right)) => {
                    format!("a role with `{right}` ({})", item.roles.join(", "))
                }
                (None, None) => "Descant".to_owned(),
            };
            Line::from(format!(
                "{what}: {} ({}); acting: {party}",
                item.detail, item.reason
            ))
        })
        .collect();
    if team.older_human_mail {
        lines.push(Line::from(
            "and older mail to you, unread: `descant inbox` shows it all",
        ));
    }
    if lines.is_empty() {
        lines.push(Line::from("nothing"));
    }
    lines.truncate(MOST_LINES);
    lines
}

/// The latest refusals, each with its code, which starts its detail.
fn refusal_lines(team: &TeamStatus, now: i64) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = team
        .refusals
        .iter()
        .map(|r| {
            let by = r
                .participant
                .map_or_else(String::new, |p| format!(" {}", who(team, p)));
            Line::from(format!("{}s ago{by}: {}", (now - r.at).max(0), r.detail))
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::from("none"));
    }
    lines.truncate(MOST_LINES);
    lines
}

/// The page of mail shown, with a title that says which page it is and how to page.
fn mail_lines(team: &TeamStatus, view: &View, ui: &Ui) -> (String, Vec<Line<'static>>) {
    let page = ui.shown_page(view);
    let mut title = match ui.before.last() {
        None => format!("mail of team {}, latest first", team.name),
        Some(before) => format!("mail of team {} before mail {before}", team.name),
    };
    if page.is_some_and(|page| page.older) {
        title.push_str("; PgDn: older mail");
    }
    if !ui.before.is_empty() {
        title.push_str("; PgUp: newer mail");
    }
    let mut lines: Vec<Line> = page
        .into_iter()
        .flat_map(|page| &page.mails)
        .map(|m| {
            let state = match m.state {
                MailState::Recorded => "recorded",
                MailState::Offered => "offered",
                MailState::Acknowledged => "acknowledged",
            };
            // An alert is Descant's, about the worker that is its sender (CHG-001).
            let from = if m.kind == Some(MailKind::Alert) {
                format!("Descant about {}", who(team, m.from))
            } else {
                who(team, m.from)
            };
            let mut line = format!("mail {}: {from} -> {}, {state}", m.mail, who(team, m.to));
            if let Some(kind) = m.kind {
                line.push_str(", ");
                line.push_str(kind.name());
            }
            if let Some(reply_to) = m.reply_to {
                line.push_str(", reply to mail ");
                line.push_str(&reply_to.to_string());
            }
            if m.redelivered {
                line.push_str(", redelivered");
            }
            Line::from(line)
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::from("no mail"));
    }
    (title, lines)
}
