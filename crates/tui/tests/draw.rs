//! The terminal view drawn without a terminal (FEAT-002/WP-018): each fact AC-015 asks for, and
//! AC-014's isolation level, appears on the screen; the keys page through a team's mail and
//! choose a team.

use descant_protocol::{
    AssignmentState, CandidateStatus, LeaseStatus, MailKind, MailPage, MailState, MailStatus,
    OpenAssignment, ParticipantState, ParticipantStatus, RefusalEntry, TeamStatus, TeamWork,
    VerificationRun, View, WaitingEntry, WaitingSubject,
};
use descant_tui::{Step, Ui, draw};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

/// The screen's text, one string per row.
fn screen(view: &View, ui: &Ui) -> String {
    sized(view, ui, 110, 40)
}

/// [`screen`] on a terminal of `width` by `height`.
fn sized(view: &View, ui: &Ui, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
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
        work: None,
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
        work: None,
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

/// Words of work that a conversation-only team's screen never shows (G-008).
const WORK_WORDS: [&str; 7] = [
    "assignment",
    "lease",
    "candidate",
    "verification",
    "repository",
    "worktree",
    "writer",
];

/// A team with work rules: the Human, a writer at `worktree`, held after failed turns with two
/// retries, and `assignments`.
fn work_view(assignments: Vec<OpenAssignment>) -> View {
    let mut view = view();
    let team = &mut view.teams[0];
    team.participants[1].isolation = Some("worktree".into());
    team.participants[1].state = ParticipantState::Running;
    team.participants[1].role = "writer".into();
    team.participants[1].held = Some(2);
    team.waiting.push(WaitingEntry {
        subject: WaitingSubject::Worker,
        mail: None,
        worker: Some(2),
        assignment: None,
        lease: None,
        reason: "held".into(),
        detail: "held after failed turns of its provider, retried 2 times since its last \
                 completed turn"
            .into(),
        party: Some(1),
        right: None,
        roles: Vec::new(),
    });
    team.work = Some(TeamWork { assignments });
    view
}

fn assignment(id: u64, state: AssignmentState) -> OpenAssignment {
    OpenAssignment {
        assignment: id,
        state,
        writable: true,
        assignee: (state != AssignmentState::Created).then_some(2),
        lease: None,
        candidate: None,
        verification: None,
    }
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn run(state: &str, exit_code: Option<i32>, detail: Option<&str>) -> VerificationRun {
    VerificationRun {
        run: 7,
        assignment: 4,
        commit: COMMIT.into(),
        state: state.into(),
        exit_code,
        keep_ignored: None,
        detail: detail.map(Into::into),
        log: None,
    }
}

/// Each work state draws as its own words: each assignment state, each lease state, a candidate
/// with contested paths, each verification result with its commit, a held worker with its
/// retries; and the level `worktree` with what it does not prevent (AC-010).
#[test]
// One case per work state, in one table: it reads best in one piece.
#[allow(clippy::too_many_lines)]
fn the_view_draws_each_work_state() {
    let lease = |state: &str| LeaseStatus {
        lease: 3,
        state: state.into(),
        holder: 2,
        isolation: "worktree".into(),
    };
    let handed_back = |run: Option<VerificationRun>| OpenAssignment {
        candidate: Some(CandidateStatus {
            candidate: 2,
            commit: COMMIT.into(),
            outside: 3,
            contested: 2,
            contested_paths: vec!["docs/a.md".into(), "src/b.rs".into()],
        }),
        verification: run,
        ..assignment(4, AssignmentState::HandedBack)
    };
    let cases: Vec<(OpenAssignment, Vec<String>)> = vec![
        (
            assignment(4, AssignmentState::Created),
            vec!["assignment 4: created, not dispatched, writable".into()],
        ),
        (
            OpenAssignment {
                writable: false,
                ..assignment(4, AssignmentState::Dispatched)
            },
            vec!["assignment 4: dispatched to 2 (writer), read-only".into()],
        ),
        (
            OpenAssignment {
                lease: Some(lease("preparing")),
                ..assignment(4, AssignmentState::Dispatched)
            },
            vec![
                "assignment 4: dispatched to 2 (writer), writable".into(),
                "  lease 3: preparing, held by 2 (writer), isolation worktree".into(),
            ],
        ),
        (
            OpenAssignment {
                lease: Some(lease("live")),
                ..assignment(4, AssignmentState::Dispatched)
            },
            vec!["  lease 3: live, held by 2 (writer), isolation worktree".into()],
        ),
        (
            handed_back(None),
            vec![
                "assignment 4: handed back by 2 (writer), writable".into(),
                format!(
                    "  candidate 2: commit {COMMIT}; 3 paths outside its scope; 2 contested: \
                     docs/a.md, src/b.rs"
                ),
            ],
        ),
        (
            handed_back(Some(run("passed", Some(0), None))),
            vec![format!(
                "  verification 7 of commit {COMMIT}: passed, exit 0"
            )],
        ),
        (
            handed_back(Some(run("failed", Some(2), None))),
            vec![format!(
                "  verification 7 of commit {COMMIT}: failed, exit 2"
            )],
        ),
        (
            handed_back(Some(run(
                "untrustworthy",
                None,
                Some("killed at its timeout"),
            ))),
            vec![format!(
                "  verification 7 of commit {COMMIT}: untrustworthy: killed at its timeout"
            )],
        ),
        (
            handed_back(Some(run(
                "undefined",
                None,
                Some("no .descant/verification.toml at the base"),
            ))),
            vec![format!(
                "  verification 7 of commit {COMMIT}: undefined: no .descant/verification.toml \
                 at the base"
            )],
        ),
        (
            handed_back(Some(run("queued", None, None))),
            vec![format!("  verification 7 of commit {COMMIT}: queued")],
        ),
        (
            handed_back(Some(run("running", None, None))),
            vec![format!("  verification 7 of commit {COMMIT}: running")],
        ),
    ];
    for (a, expected) in cases {
        let text = sized(&work_view(vec![a]), &Ui::default(), 160, 50);
        let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
        assert_shows(&text, &expected);
        assert_shows(
            &text,
            &[
                "open assignments",
                "2 writer: pi, running, isolation worktree, started by 1 (the Human), held after \
                 failed turns, retried 2 times",
                "worker 2 (writer): held after failed turns of its provider, retried 2 times",
                "isolation `worktree` contains nothing: the writer works in a copy of its own",
            ],
        );
    }
}

/// Every view of a worker shows its level and what the level does not prevent, and no text
/// calls a level containment (AC-010).
#[test]
fn no_level_is_called_containment() {
    let text = sized(
        &work_view(vec![assignment(4, AssignmentState::Created)]),
        &Ui::default(),
        110,
        50,
    );
    // Wrapped at the width: the sentence joined again.
    let joined: String = text
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        joined.contains("and the checks at handback detect what a writer changed in its own copy, not elsewhere."),
        "{text}"
    );
    for word in ["containment", "contained", "sandbox", "isolated"] {
        assert!(!joined.to_lowercase().contains(word), "{word:?} in\n{text}");
    }
}

/// Past the box's lines, the last one points to the full list.
#[test]
fn many_assignments_point_to_the_list() {
    let assignments = (1..=20)
        .map(|id| assignment(id, AssignmentState::Created))
        .collect();
    let text = sized(&work_view(assignments), &Ui::default(), 110, 60);
    assert_shows(
        &text,
        &[
            "assignment 1: created",
            "and more: `descant assignment list` shows every one",
        ],
    );
    assert!(!text.contains("assignment 20:"), "{text}");
}

/// A team with work rules and no open assignment says so; a conversation-only team shows no
/// work concept at all (G-008).
#[test]
fn a_conversation_only_team_shows_no_work() {
    let text = screen(&work_view(Vec::new()), &Ui::default());
    assert_shows(&text, &["open assignments", "no open assignment"]);

    let text = screen(&view(), &Ui::default());
    for word in WORK_WORDS {
        assert!(!text.to_lowercase().contains(word), "{word:?} in\n{text}");
    }
}

/// AC-018: an answer of the size 100,000 mails and 5,000 assignments give (250 open
/// assignments, each handed back with a candidate and a run, a waiting item for each, 21 mails
/// not acknowledged, a page of 50) is drawn well within the 100 ms the daemon's test leaves of
/// 500 ms.
#[test]
fn ac_018_a_view_of_a_long_history_draws_quickly() {
    let mut view = work_view(
        (1..=250)
            .map(|id| OpenAssignment {
                candidate: Some(CandidateStatus {
                    candidate: 1,
                    commit: COMMIT.into(),
                    outside: 1,
                    contested: 1,
                    contested_paths: vec!["shared".into()],
                }),
                verification: Some(run("passed", Some(0), None)),
                ..assignment(id, AssignmentState::HandedBack)
            })
            .collect(),
    );
    let team = &mut view.teams[0];
    team.mail = (1..=21)
        .map(|m| mail(m, 2, 1, MailState::Recorded, false))
        .collect();
    team.waiting.extend((1..=250).map(|a| WaitingEntry {
        subject: WaitingSubject::Assignment,
        mail: None,
        worker: None,
        assignment: Some(a),
        lease: None,
        reason: "to_be_decided".into(),
        detail: "handed back, to be decided".into(),
        party: None,
        right: Some("decide".into()),
        roles: vec!["chair".into()],
    }));
    view.mail[0].mails = (1..=50)
        .map(|m| mail(m, 2, 1, MailState::Acknowledged, false))
        .collect();
    let mut terminal = Terminal::new(TestBackend::new(200, 60)).unwrap();
    let mut took = Vec::new();
    for _ in 0..10 {
        let started = std::time::Instant::now();
        terminal
            .draw(|frame| draw(frame, &view, &Ui::default(), 100))
            .unwrap();
        took.push(started.elapsed());
    }
    eprintln!("AC-018 (FEAT-004): the view drew in {took:?}");
    let slowest = took.iter().max().unwrap();
    assert!(*slowest < std::time::Duration::from_millis(100), "{took:?}");
}
