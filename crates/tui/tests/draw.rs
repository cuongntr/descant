//! The terminal view drawn without a terminal (FEAT-002/WP-018): each fact AC-015 asks for, and
//! AC-014's isolation level, appears on the screen; the keys page through a team's mail and
//! choose a team.

use descant_protocol::{
    MailKind, MailPage, MailState, MailStatus, ParticipantState, ParticipantStatus, RefusalEntry,
    TeamStatus, View, WaitingEntry, WaitingSubject,
};
use descant_tui::{Step, Ui, draw};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

/// The screen's text, one string per row.
fn screen(view: &View, ui: &Ui) -> String {
    let mut terminal = Terminal::new(TestBackend::new(110, 40)).unwrap();
    terminal.draw(|frame| draw(frame, view, ui, 100)).unwrap();
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_shows(text: &str, expected: &[&str]) {
    for line in expected {
        assert!(text.contains(line), "{line:?} not on the screen:\n{text}");
    }
}

fn mail(mail: u64, from: u64, to: u64, state: MailState, redelivered: bool) -> MailStatus {
    MailStatus {
        mail,
        from,
        to,
        state,
        redelivered,
        kind: None,
        reply_to: None,
    }
}

/// An open team with the Human and a stopped worker, mail in each state, a refusal and a
/// waiting item; and a closed team.
fn view() -> View {
    let council = TeamStatus {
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
        mail: vec![mail(9, 1, 2, MailState::Recorded, true)],
        refusals: vec![RefusalEntry {
            participant: Some(2),
            detail: "route_not_allowed: send: the score does not let role `member` message role \
                     `x`"
            .into(),
            at: 90,
        }],
        waiting: vec![WaitingEntry {
            subject: WaitingSubject::Mail,
            mail: Some(9),
            worker: None,
            assignment: None,
            lease: None,
            reason: "recipient_stopped".into(),
            detail: "its recipient is stopped".into(),
            party: Some(1),
            right: None,
            roles: Vec::new(),
        }],
    };
    let old = TeamStatus {
        name: "old".into(),
        score: "slp".into(),
        closed: true,
        older_human_mail: false,
        participants: Vec::new(),
        mail: Vec::new(),
        refusals: Vec::new(),
        waiting: Vec::new(),
    };
    View {
        teams: vec![council, old],
        mail: vec![MailPage {
            team: "council".into(),
            mails: vec![
                mail(9, 1, 2, MailState::Recorded, true),
                MailStatus {
                    kind: Some(MailKind::Ask),
                    reply_to: Some(7),
                    ..mail(8, 2, 1, MailState::Offered, false)
                },
                mail(7, 1, 2, MailState::Acknowledged, false),
            ],
            older: true,
        }],
    }
}

/// An alert is Descant's, about the worker that is its sender, not the worker's own mail.
#[test]
fn the_view_shows_an_alert_as_descants() {
    let mut view = view();
    let alert = &mut view.mail[0].mails[1];
    alert.kind = Some(MailKind::Alert);
    alert.reply_to = None;
    let text = screen(&view, &Ui::default());
    assert_shows(
        &text,
        &["mail 8: Descant about 2 (member) -> 1 (the Human), offered, alert"],
    );
}

#[test]
fn the_view_shows_each_team_participant_mail_refusal_and_waiting_item() {
    let text = screen(&view(), &Ui::default());
    assert_shows(
        &text,
        &[
            " council ",
            " old (closed) ",
            "1 chair: the Human",
            "2 member: pi, stopped, isolation none, started by 1 (the Human)",
            "mail 9: 1 (the Human) -> 2 (member), recorded, redelivered",
            "mail 8: 2 (member) -> 1 (the Human), offered, ask, reply to mail 7",
            "mail 7: 1 (the Human) -> 2 (member), acknowledged",
            "10s ago 2 (member): route_not_allowed: send:",
            "mail 9: its recipient is stopped (recipient_stopped); acting: 1 (the Human)",
            "PgDn: older mail",
            "isolation `none` prevents nothing",
        ],
    );
    assert!(!text.contains("PgUp: newer mail"), "{text}");
    assert!(
        !text.contains("mail 8: 2 (member) -> 1 (the Human), offered, redelivered"),
        "only a redelivered mail is marked so:\n{text}"
    );
}

#[test]
fn page_down_shows_older_mail_and_page_up_comes_back() {
    let view = view();
    let mut ui = Ui::default();

    assert_eq!(
        ui.key(&view, KeyCode::PageDown, KeyModifiers::NONE),
        Step::Ask
    );
    assert_eq!(ui.before, [7], "the page ends before the oldest mail shown");
    // The daemon's answer to `view` with the team and mail 7.
    ui.page = Some(MailPage {
        team: "council".into(),
        mails: vec![mail(6, 2, 1, MailState::Acknowledged, true)],
        older: false,
    });
    let text = screen(&view, &ui);
    assert_shows(
        &text,
        &[
            "before mail 7",
            "PgUp: newer mail",
            "mail 6: 2 (member) -> 1 (the Human), acknowledged, redelivered",
        ],
    );
    assert!(!text.contains("PgDn: older mail"), "{text}");
    assert!(!text.contains("mail 9: 1 (the Human) -> 2"), "{text}");

    assert_eq!(
        ui.key(&view, KeyCode::PageDown, KeyModifiers::NONE),
        Step::Stay,
        "nothing is older"
    );
    assert_eq!(
        ui.key(&view, KeyCode::PageUp, KeyModifiers::NONE),
        Step::Ask
    );
    assert_eq!(ui.before, Vec::<u64>::new(), "back at the latest page");
    assert_shows(&screen(&view, &ui), &["mail 9: 1 (the Human) -> 2"]);
}

#[test]
fn the_keys_choose_a_team_and_quit() {
    let view = view();
    let mut ui = Ui::default();
    assert_eq!(ui.key(&view, KeyCode::Up, KeyModifiers::NONE), Step::Stay);
    assert_eq!(
        ui.key(&view, KeyCode::Char('j'), KeyModifiers::NONE),
        Step::Ask
    );
    assert_eq!(ui.team, 1);
    assert_shows(&screen(&view, &ui), &["team old (score slp) is closed"]);
    assert_eq!(ui.key(&view, KeyCode::Down, KeyModifiers::NONE), Step::Stay);
    assert_eq!(
        ui.key(&view, KeyCode::Char('k'), KeyModifiers::NONE),
        Step::Ask
    );
    assert_eq!(ui.team, 0);
    for key in [KeyCode::Char('q'), KeyCode::Esc] {
        assert_eq!(ui.key(&view, key, KeyModifiers::NONE), Step::Quit);
    }
    assert_eq!(
        ui.key(&view, KeyCode::Char('c'), KeyModifiers::CONTROL),
        Step::Quit
    );
}

#[test]
fn no_teams_and_a_failed_call_are_said() {
    let ui = Ui {
        error: Some("daemon_unreachable: no daemon is running".into()),
        ..Ui::default()
    };
    assert_shows(
        &screen(&View::default(), &ui),
        &[
            "no teams; found one with `descant team found <score>`",
            "the daemon: daemon_unreachable: no daemon is running",
        ],
    );
}

/// The Human's older unread mail, which `status` leaves out, is pointed to.
#[test]
fn older_unread_mail_to_the_human_points_to_the_inbox() {
    let mut view = view();
    view.teams[0].older_human_mail = true;
    assert_shows(
        &screen(&view, &Ui::default()),
        &["older mail to you, unread: `descant inbox` shows it all"],
    );
}
