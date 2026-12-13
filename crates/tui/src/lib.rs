//! The terminal view (FEAT-002/WP-018, AC-015): a read-only client of the daemon. It asks
//! `view` once a second and draws what `status` shows, with each team's latest mail in every
//! state, and older mail a page at a time.
//!
//! It is split so that everything but the terminal can be tested without one: [`draw`] is a
//! pure function from the daemon's answer and the [`Ui`] state to a frame, and [`Ui::key`]
//! decides what a key does. [`run`] alone touches the terminal and the socket.

mod draw;
pub mod text;

use std::time::{Duration, Instant};

use descant_client::Client;
use descant_protocol::{Credential, MailPage, View, ViewArgs};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};

pub use draw::draw;

/// How often the view asks the daemon again: there is no subscription method in Phase 1.
const POLL: Duration = Duration::from_secs(1);

/// What the person looking at the view chose, and what the last call left to show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ui {
    /// The chosen team, an index into the view's teams.
    pub team: usize,
    /// The older pages paged to, the latest last: each the mail id its page ends before.
    /// Empty while the team's latest mail shows.
    pub before: Vec<u64>,
    /// The page `before` asked for, once the daemon answered it.
    pub page: Option<MailPage>,
    /// Why the last call failed; shown until one succeeds.
    pub error: Option<String>,
}

/// What a key asks of the loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do.
    Stay,
    /// Ask the daemon now, not at the next poll: the team or the page changed.
    Ask,
    /// Leave the view.
    Quit,
}

impl Ui {
    /// The page of mail to show for the chosen team: the older page paged to, or the latest.
    #[must_use]
    pub fn shown_page<'a>(&'a self, view: &'a View) -> Option<&'a MailPage> {
        if self.before.is_empty() {
            let team = view.teams.get(self.team)?;
            view.mail.iter().find(|page| page.team == team.name)
        } else {
            self.page.as_ref()
        }
    }

    /// What `key` does: q, Esc or Ctrl-C quits; Up/Down or k/j choose a team; Page Down or
    /// Space goes to older mail, Page Up or b back to newer.
    pub fn key(&mut self, view: &View, key: KeyCode, modifiers: KeyModifiers) -> Step {
        match key {
            KeyCode::Char('q') | KeyCode::Esc => Step::Quit,
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => Step::Quit,
            KeyCode::Up | KeyCode::Char('k') if self.team > 0 => self.choose(self.team - 1),
            KeyCode::Down | KeyCode::Char('j') if self.team + 1 < view.teams.len() => {
                self.choose(self.team + 1)
            }
            KeyCode::PageDown | KeyCode::Char(' ') => {
                let oldest = self
                    .shown_page(view)
                    .filter(|page| page.older)
                    .and_then(|page| page.mails.last())
                    .map(|mail| mail.mail);
                match oldest {
                    Some(oldest) => {
                        self.before.push(oldest);
                        Step::Ask
                    }
                    None => Step::Stay,
                }
            }
            KeyCode::PageUp | KeyCode::Char('b') if !self.before.is_empty() => {
                self.before.pop();
                // The page left is stale; the latest is in the view already.
                self.page = None;
                Step::Ask
            }
            _ => Step::Stay,
        }
    }

    /// Chooses another team, at its latest mail.
    fn choose(&mut self, team: usize) -> Step {
        self.team = team;
        self.before.clear();
        self.page = None;
        Step::Ask
    }
}

/// Runs the view in the terminal until the person quits. `connect` gives a connection to the
/// daemon and the Human's credential; it is called again after a call fails, so the view
/// carries on once a stopped daemon runs again.
///
/// # Errors
///
/// The terminal failed.
pub fn run(connect: impl FnMut() -> Result<(Client, Credential), String>) -> Result<(), String> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, connect);
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    mut connect: impl FnMut() -> Result<(Client, Credential), String>,
) -> Result<(), String> {
    let mut daemon = None;
    let mut view = View::default();
    let mut ui = Ui::default();
    let mut next_ask = Instant::now();
    loop {
        if Instant::now() >= next_ask {
            ask(&mut daemon, &mut connect, &mut view, &mut ui);
            next_ask = Instant::now() + POLL;
        }
        terminal
            .draw(|frame| draw(frame, &view, &ui, now()))
            .map_err(|e| format!("the terminal: {e}"))?;
        let wait = next_ask.saturating_duration_since(Instant::now());
        if !event::poll(wait).map_err(|e| format!("the terminal: {e}"))? {
            continue;
        }
        let event = event::read().map_err(|e| format!("the terminal: {e}"))?;
        if let Event::Key(key) = event
            && key.kind == KeyEventKind::Press
        {
            match ui.key(&view, key.code, key.modifiers) {
                Step::Quit => return Ok(()),
                Step::Ask => next_ask = Instant::now(),
                Step::Stay => {}
            }
        }
    }
}

/// Asks the daemon for the view, and for the older page paged to, if any. What it answered last
/// stays shown when a call fails, with the failure.
fn ask(
    daemon: &mut Option<(Client, Credential)>,
    connect: &mut impl FnMut() -> Result<(Client, Credential), String>,
    view: &mut View,
    ui: &mut Ui,
) {
    if daemon.is_none() {
        match connect() {
            Ok(connected) => *daemon = Some(connected),
            Err(e) => {
                ui.error = Some(e);
                return;
            }
        }
    }
    let Some((client, credential)) = daemon.as_mut() else {
        return;
    };
    match client.view(credential, ViewArgs::default()) {
        Ok(answer) => *view = answer,
        Err(e) => {
            ui.error = Some(e.to_string());
            // The next ask connects again.
            *daemon = None;
            return;
        }
    }
    ui.error = None;
    ui.team = ui.team.min(view.teams.len().saturating_sub(1));
    let (Some(&before), Some(team)) = (ui.before.last(), view.teams.get(ui.team)) else {
        return;
    };
    let args = ViewArgs {
        team: Some(team.name.clone()),
        before: Some(before),
    };
    match client.view(credential, args) {
        Ok(answer) => ui.page = answer.mail.into_iter().next(),
        // The team was closed meanwhile, say: back to its latest mail, with why.
        Err(e) => {
            ui.error = Some(e.to_string());
            ui.before.clear();
            ui.page = None;
        }
    }
}

/// Seconds since the Unix epoch, for the age of refusals.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}
