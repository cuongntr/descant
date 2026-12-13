//! The waiting view (FEAT-002 design, "Waiting view"): every mail not yet acknowledged and
//! every worker that holds something up, each with why it waits and the party who must act.
//!
//! Every state is matched without a catch-all arm (`wildcard_enum_match_arm` is denied in this
//! crate), so a new state cannot be added without deciding its reason and its party.
//! Time never acknowledges or redelivers anything: a turn long without an event is shown as
//! silent, and nothing more.

use std::fmt;

use crate::assignment::{LeaseState, State};
use crate::ids::{AssignmentId, LeaseId, MailId, ParticipantId, TurnId};
use crate::score::Right;
use crate::turn::MAX_RETRIES;

/// How long a worker's open turn may go without an event before it is shown as silent.
pub const SILENT_AFTER_SECS: u64 = 45;

/// What a team's waiting view is computed from: what the store holds of it, and what the
/// daemon knows of its running workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The Human's participant in the team.
    pub human: ParticipantId,
    /// The mail recorded for the Human and not offered, oldest first.
    pub human_pending: Vec<MailId>,
    /// The mail offered to the Human in the open turn of the session attending the team, and
    /// that turn (FEAT-003).
    pub human_offered: Option<(TurnId, Vec<MailId>)>,
    /// The session attending the team, if one does, as waking sees it (FEAT-003 design,
    /// "The waiting view").
    pub session: Option<Attending>,
    /// Every worker of the team.
    pub workers: Vec<WorkerFacts>,
}

/// One worker, and the mail it holds that is not acknowledged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerFacts {
    /// Its participant id.
    pub id: ParticipantId,
    /// The participant that started it; the Human when `None`.
    pub started_by: Option<ParticipantId>,
    /// Whether it runs.
    pub run: Run,
    /// Why it last stopped, in words, if it ever did.
    pub stopped_why: Option<String>,
    /// The mail recorded for it and not offered, oldest first.
    pub pending: Vec<MailId>,
    /// The mail offered in its open turn, oldest first.
    pub offered: Vec<MailId>,
    /// Its retries since its last completed turn, when it is held after failed turns
    /// (CHG-001).
    pub held: Option<u32>,
}

/// The session attending a team, as waking sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attending {
    /// The daemon has seen no turn of it start or end since it started.
    Unknown,
    /// A turn of it has started and not ended.
    Busy,
    /// Idle, with a wake given and its turn not yet started.
    Woken,
    /// Idle, with a wake given whose `codex queue` failed, in these words: it may still have
    /// queued the wake, and the session's next turn shows whether it did.
    WokenUnconfirmed(String),
    /// Idle, with a waiter and no wake given yet.
    Waiting,
    /// Idle, with no waiter left: Claude Code's ended at its timeout, or its call closed.
    NoWaiter,
    /// Idle, with ten wakes given since the person's last turn.
    WakesSpent,
}

/// Whether a worker runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    /// Its task runs; `quiet_secs` is how long since its last event, or since its open turn
    /// was written to it, whichever is later.
    Running {
        /// Its open turn, if it has one.
        open_turn: Option<TurnId>,
        /// Seconds without an event.
        quiet_secs: u64,
    },
    /// No process of it runs.
    Stopped,
    /// Its process is still recorded, but no task runs it: a stop failed, and something of it
    /// may still run.
    Unconfirmed,
}

/// What waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// A mail.
    Mail(MailId),
    /// A worker.
    Worker(ParticipantId),
    /// An assignment (FEAT-004).
    Assignment(AssignmentId),
    /// A lease (FEAT-004).
    Lease(LeaseId),
}

/// Who must act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Party {
    /// A participant of the team: the Human, or a worker.
    Participant(ParticipantId),
    /// Descant itself.
    Descant,
    /// The participants whose role has this right, whichever of them acts.
    Roles(Right),
}

/// Why something waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// A mail to the Human, unread: `descant inbox` shows it.
    UnreadByHuman,
    /// A mail for a running worker with no open turn: Descant offers it next.
    ToBeOffered,
    /// A mail for a worker whose open turn must end first.
    QueuedBehind(TurnId),
    /// A mail for a worker that is stopped or unconfirmed.
    RecipientStopped,
    /// A mail offered in the worker's open turn.
    InTurn(TurnId),
    /// A worker in its open turn, heard from within [`SILENT_AFTER_SECS`].
    Working(TurnId),
    /// A worker in its open turn, not heard from for `quiet_secs`.
    Silent {
        /// The open turn.
        turn: TurnId,
        /// Seconds without an event.
        quiet_secs: u64,
    },
    /// A stopped worker with mail pending.
    Stopped {
        /// Why it stopped, in words.
        why: String,
        /// How many mails wait for it.
        pending: usize,
    },
    /// A worker whose stop failed: something of it may still run.
    Unconfirmed {
        /// Why it stopped, in words.
        why: String,
    },
    /// A mail to the Human, whose idle session was woken: taken in its next turn.
    Woken,
    /// A mail to the Human, whose idle Codex session was woken by a `codex queue` that failed.
    WokenUnconfirmed {
        /// The command's failure, in words.
        why: String,
    },
    /// A mail to the Human, whose session is in a turn: taken in a turn after it.
    AfterTurn,
    /// A mail to the Human, whose session was not woken: it is taken at the person's next
    /// prompt.
    NotWoken(NotWoken),
    /// An assignment created and not dispatched.
    NotDispatched,
    /// An assignment its running assignee works on.
    BeingWorkedOn,
    /// An assignment whose assignee asked and has no answer yet.
    Asked,
    /// An assignment whose assignee is a stopped worker: it can be reclaimed.
    HolderStopped,
    /// A handed-back assignment whose candidate's verification is queued or running.
    Verifying,
    /// A handed-back assignment to be decided.
    ToBeDecided,
    /// A lease taken by a dispatch whose copy is being prepared.
    Dispatching,
    /// A live lease whose holder is a stopped worker: it can be reclaimed.
    LeaseHolderStopped,
    /// A worker held after failed turns of its provider (CHG-001): `retry` offers its mail
    /// again.
    Held {
        /// Its retries since its last completed turn.
        retries: u32,
    },
    /// A mail for a worker held after failed turns.
    RecipientHeld,
}

/// Why a session with mail pending for the Human was not woken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotWoken {
    /// Its waiter has ended (Claude Code's timeout, or its call closed).
    NoWaiter,
    /// Ten wakes were given since the person's last turn.
    WakesSpent,
    /// Its state is unknown since the daemon started.
    Unknown,
}

/// One thing that waits, why, and who must act.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingItem {
    /// What waits.
    pub subject: Subject,
    /// Why.
    pub reason: Reason,
    /// Who must act.
    pub party: Party,
}

/// Every mail and worker of a team that waits, workers first, each followed by its mail.
#[must_use]
pub fn waiting(facts: &Facts) -> Vec<WaitingItem> {
    let mut items = Vec::new();
    for worker in &facts.workers {
        items.extend(worker_items(worker, facts));
    }
    let human = Party::Participant(facts.human);
    let pending = match &facts.session {
        None => Reason::UnreadByHuman,
        Some(Attending::Unknown) => Reason::NotWoken(NotWoken::Unknown),
        Some(Attending::Busy) => Reason::AfterTurn,
        // A waiter of an idle session with mail pending is woken in the same step of the
        // daemon that records the mail; a view never finds one still waiting.
        Some(Attending::Woken | Attending::Waiting) => Reason::Woken,
        Some(Attending::WokenUnconfirmed(why)) => Reason::WokenUnconfirmed { why: why.clone() },
        Some(Attending::NoWaiter) => Reason::NotWoken(NotWoken::NoWaiter),
        Some(Attending::WakesSpent) => Reason::NotWoken(NotWoken::WakesSpent),
    };
    if let Some((turn, offered)) = &facts.human_offered {
        for &mail in offered {
            items.push(WaitingItem {
                subject: Subject::Mail(mail),
                reason: Reason::InTurn(*turn),
                party: human,
            });
        }
    }
    for &mail in &facts.human_pending {
        items.push(WaitingItem {
            subject: Subject::Mail(mail),
            reason: pending.clone(),
            party: human,
        });
    }
    items
}

/// One open assignment, as the waiting view needs it (FEAT-004 design, "The waiting view").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignmentFacts {
    /// Its id.
    pub id: AssignmentId,
    /// Its state; final ones wait for nothing.
    pub state: State,
    /// Its assignee, and whether it is a worker that has stopped.
    pub assignee: Option<(ParticipantId, bool)>,
    /// Whether its assignee asked a question that has no answer since.
    pub question_open: bool,
    /// Whether a verification of its latest candidate is queued or running.
    pub verifying: bool,
}

/// One lease, as the waiting view needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseFacts {
    /// Its id.
    pub id: LeaseId,
    /// The assignment it was taken for.
    pub assignment: AssignmentId,
    /// Its state; released and superseded ones wait for nothing.
    pub state: LeaseState,
    /// Whether its holder is a worker that has stopped.
    pub holder_stopped: bool,
}

/// Every open assignment and holding lease of a team that waits, each with why and who must
/// act.
#[must_use]
pub fn work(assignments: &[AssignmentFacts], leases: &[LeaseFacts]) -> Vec<WaitingItem> {
    let mut items = Vec::new();
    for a in assignments {
        let waits = match a.state {
            State::Accepted | State::Abandoned => None,
            State::Created => Some((Reason::NotDispatched, Party::Roles(Right::Dispatch))),
            State::Dispatched => Some(match a.assignee {
                Some((_, true)) => (Reason::HolderStopped, Party::Roles(Right::Dispatch)),
                _ if a.question_open => (Reason::Asked, Party::Roles(Right::Answer)),
                Some((assignee, false)) => (Reason::BeingWorkedOn, Party::Participant(assignee)),
                None => (Reason::NotDispatched, Party::Roles(Right::Dispatch)),
            }),
            State::HandedBack if a.verifying => Some((Reason::Verifying, Party::Descant)),
            State::HandedBack => Some((Reason::ToBeDecided, Party::Roles(Right::Decide))),
        };
        if let Some((reason, party)) = waits {
            items.push(WaitingItem {
                subject: Subject::Assignment(a.id),
                reason,
                party,
            });
        }
    }
    for lease in leases {
        let waits = match lease.state {
            LeaseState::Preparing => Some((Reason::Dispatching, Party::Descant)),
            LeaseState::Live if lease.holder_stopped => {
                Some((Reason::LeaseHolderStopped, Party::Roles(Right::Dispatch)))
            }
            // A live lease of a running holder waits on its assignment, which shows it.
            LeaseState::Live | LeaseState::Released | LeaseState::Superseded => None,
        };
        if let Some((reason, party)) = waits {
            items.push(WaitingItem {
                subject: Subject::Lease(lease.id),
                reason,
                party,
            });
        }
    }
    items
}

/// What a worker's state decides: its own item, if it holds something up; why its pending mail
/// waits, and on whom; and its open turn, which its offered mail is in.
struct Decided {
    own: Option<(Reason, Party)>,
    pending: (Reason, Party),
    open_turn: Option<TurnId>,
}

/// A worker's own item, if it holds something up, then one item for each of its mails.
fn worker_items(worker: &WorkerFacts, facts: &Facts) -> Vec<WaitingItem> {
    let human = facts.human;
    // Whoever may stop it or start it again: its starter, and always the Human.
    let starter = Party::Participant(worker.started_by.unwrap_or(human));
    let itself = Party::Participant(worker.id);
    let decided = match (worker.held, worker.run) {
        // Held at a turn's end, so with no open turn: nothing is offered to it until a retry,
        // which its starter makes, or the Human when the starter is a worker that does not run
        // (CHG-001), is held itself, or has used its retries.
        (
            Some(retries),
            Run::Running {
                open_turn: None, ..
            }
            | Run::Stopped,
        ) => {
            let acting = match worker.started_by {
                Some(by) if by != human && (!may_act(facts, by) || retries >= MAX_RETRIES) => {
                    Party::Participant(human)
                }
                _ => starter,
            };
            Decided {
                own: Some((Reason::Held { retries }, acting)),
                pending: (Reason::RecipientHeld, acting),
                open_turn: None,
            }
        }
        (_, run) => decide_run(worker, run, starter, itself),
    };
    let Decided {
        own,
        pending,
        open_turn: offered,
    } = decided;
    let mut items = Vec::new();
    if let Some((reason, party)) = own {
        items.push(WaitingItem {
            subject: Subject::Worker(worker.id),
            reason,
            party,
        });
    }
    // Mail offered in a turn that is no longer open cannot be: the store returns it to pending
    // as the turn ends. Shown under the open turn when there is one, else as pending.
    for &mail in &worker.offered {
        let (reason, party) = match offered {
            Some(turn) => (Reason::InTurn(turn), itself),
            None => pending.clone(),
        };
        items.push(WaitingItem {
            subject: Subject::Mail(mail),
            reason,
            party,
        });
    }
    for &mail in &worker.pending {
        let (reason, party) = pending.clone();
        items.push(WaitingItem {
            subject: Subject::Mail(mail),
            reason,
            party,
        });
    }
    items
}

/// What a worker's run decides when it is not held (or, held, has an open turn or an
/// unconfirmed stop, which come first).
fn decide_run(worker: &WorkerFacts, run: Run, starter: Party, itself: Party) -> Decided {
    let why = || {
        worker
            .stopped_why
            .clone()
            .unwrap_or_else(|| "no reason was recorded".to_owned())
    };
    match run {
        Run::Running {
            open_turn: Some(turn),
            quiet_secs,
        } => Decided {
            own: Some(if quiet_secs >= SILENT_AFTER_SECS {
                (Reason::Silent { turn, quiet_secs }, starter)
            } else {
                (Reason::Working(turn), itself)
            }),
            pending: (Reason::QueuedBehind(turn), itself),
            open_turn: Some(turn),
        },
        Run::Running {
            open_turn: None, ..
        } => Decided {
            own: None,
            pending: (Reason::ToBeOffered, Party::Descant),
            open_turn: None,
        },
        Run::Stopped => Decided {
            own: (!worker.pending.is_empty()).then(|| {
                let reason = Reason::Stopped {
                    why: why(),
                    pending: worker.pending.len(),
                };
                (reason, starter)
            }),
            pending: (Reason::RecipientStopped, starter),
            open_turn: None,
        },
        Run::Unconfirmed => Decided {
            own: Some((Reason::Unconfirmed { why: why() }, starter)),
            pending: (Reason::RecipientStopped, starter),
            open_turn: None,
        },
    }
}

/// Whether the worker `id` of the team runs.
/// Whether worker `id` runs and is not held, so it can act on what it is told.
fn may_act(facts: &Facts, id: ParticipantId) -> bool {
    facts
        .workers
        .iter()
        .any(|w| w.id == id && w.held.is_none() && matches!(w.run, Run::Running { .. }))
}

impl Reason {
    /// The reason's stable name, for scripts.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnreadByHuman => "unread",
            Self::Held { .. } => "held",
            Self::RecipientHeld => "recipient_held",
            Self::ToBeOffered => "to_be_offered",
            Self::QueuedBehind(_) => "queued",
            Self::RecipientStopped => "recipient_stopped",
            Self::InTurn(_) => "in_turn",
            Self::Working(_) => "working",
            Self::Silent { .. } => "silent",
            Self::Stopped { .. } => "stopped",
            Self::Unconfirmed { .. } => "unconfirmed",
            Self::Woken => "woken",
            Self::WokenUnconfirmed { .. } => "woken_unconfirmed",
            Self::AfterTurn => "after_turn",
            Self::NotWoken(NotWoken::NoWaiter) => "not_woken_no_waiter",
            Self::NotWoken(NotWoken::WakesSpent) => "not_woken_wakes",
            Self::NotWoken(NotWoken::Unknown) => "not_woken_unknown",
            Self::NotDispatched => "not_dispatched",
            Self::BeingWorkedOn => "being_worked_on",
            Self::Asked => "asked",
            Self::HolderStopped => "holder_stopped",
            Self::Verifying => "verifying",
            Self::ToBeDecided => "to_be_decided",
            Self::Dispatching => "dispatching",
            Self::LeaseHolderStopped => "lease_holder_stopped",
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnreadByHuman => f.write_str("unread; `descant inbox` shows it"),
            Self::Held { retries } => write!(
                f,
                "held after failed turns of its provider, retried {retries} time{} since its \
                 last completed turn; `descant retry` offers its mail again",
                if *retries == 1 { "" } else { "s" }
            ),
            Self::RecipientHeld => {
                f.write_str("its recipient is held after failed turns; a retry offers it")
            }
            Self::ToBeOffered => f.write_str("to be offered to its recipient"),
            Self::QueuedBehind(turn) => {
                write!(f, "queued behind its recipient's turn {}", turn.get())
            }
            Self::RecipientStopped => {
                f.write_str("its recipient is stopped; starting it again delivers it")
            }
            Self::InTurn(turn) => write!(f, "offered in turn {}", turn.get()),
            Self::Working(turn) => write!(f, "working in turn {}", turn.get()),
            Self::Silent { turn, quiet_secs } => write!(
                f,
                "silent: no event for {quiet_secs} s in turn {}; it may still be working, and \
                 stopping it returns its mail, marked redelivered",
                turn.get()
            ),
            Self::Stopped { why, pending } => write!(
                f,
                "stopped ({why}), with {pending} mail{} pending; start it again with `descant \
                 start --again`",
                if *pending == 1 { "" } else { "s" }
            ),
            Self::Unconfirmed { why } => write!(
                f,
                "its stop failed ({why}) and something of it may still run; starting it again \
                 looks for it first"
            ),
            Self::Woken => f.write_str("woken; taken in the session's next turn"),
            Self::WokenUnconfirmed { why } => write!(
                f,
                "woken, unconfirmed: `codex queue` failed ({why}); taken in the session's next \
                 turn"
            ),
            Self::AfterTurn => f.write_str(
                "taken in a turn after the session's current one; a turn the person \
                 interrupted ends only at their next prompt",
            ),
            Self::NotWoken(NotWoken::NoWaiter) => f.write_str(
                "not woken: the session's waiter has ended; taken at the person's next prompt",
            ),
            Self::NotWoken(NotWoken::WakesSpent) => f.write_str(
                "not woken: ten wakes in a row without the person; taken at the person's next \
                 prompt",
            ),
            Self::NotWoken(NotWoken::Unknown) => f.write_str(
                "not woken: the session's state is unknown since the daemon started; taken at \
                 its next turn",
            ),
            Self::NotDispatched => f.write_str("not dispatched"),
            Self::BeingWorkedOn => f.write_str("being worked on by its assignee"),
            Self::Asked => f.write_str("its assignee asked, and waits for an answer"),
            Self::HolderStopped => {
                f.write_str("its assignee has stopped; start it again, or reclaim the assignment")
            }
            Self::Verifying => f.write_str("its candidate is being verified"),
            Self::ToBeDecided => f.write_str("handed back, to be decided"),
            Self::Dispatching => f.write_str("dispatching: the writer's copy is being prepared"),
            Self::LeaseHolderStopped => {
                f.write_str("held by a stopped worker; start it again, or reclaim its assignment")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUMAN: ParticipantId = ParticipantId::new(1);

    fn worker(id: u64, run: Run) -> WorkerFacts {
        WorkerFacts {
            id: ParticipantId::new(id),
            started_by: Some(HUMAN),
            run,
            stopped_why: Some("the process exited".into()),
            pending: Vec::new(),
            offered: Vec::new(),
            held: None,
        }
    }

    fn facts(workers: Vec<WorkerFacts>) -> Facts {
        Facts {
            human: HUMAN,
            human_pending: Vec::new(),
            human_offered: None,
            session: None,
            workers,
        }
    }

    fn running(turn: Option<u64>, quiet_secs: u64) -> Run {
        Run::Running {
            open_turn: turn.map(TurnId::new),
            quiet_secs,
        }
    }

    #[test]
    fn nothing_waits_on_an_idle_worker_or_a_stopped_one_with_no_mail() {
        let view = waiting(&facts(vec![
            worker(2, running(None, 600)),
            worker(3, Run::Stopped),
        ]));
        assert_eq!(view, []);
    }

    #[test]
    fn a_turn_quiet_for_45_seconds_is_silent_and_waits_on_the_starter() {
        let mut w = worker(2, running(Some(7), SILENT_AFTER_SECS - 1));
        w.started_by = Some(ParticipantId::new(5));
        w.offered = vec![MailId::new(9)];
        let view = waiting(&facts(vec![w.clone()]));
        assert_eq!(view[0].reason, Reason::Working(TurnId::new(7)));
        assert_eq!(view[0].party, Party::Participant(ParticipantId::new(2)));
        assert_eq!(view[1].subject, Subject::Mail(MailId::new(9)));
        assert_eq!(view[1].reason, Reason::InTurn(TurnId::new(7)));

        w.run = running(Some(7), SILENT_AFTER_SECS);
        let view = waiting(&facts(vec![w]));
        assert_eq!(
            view[0].reason,
            Reason::Silent {
                turn: TurnId::new(7),
                quiet_secs: SILENT_AFTER_SECS
            }
        );
        assert_eq!(view[0].party, Party::Participant(ParticipantId::new(5)));
    }

    #[test]
    fn each_mail_waits_on_whoever_its_recipients_state_names() {
        let mut busy = worker(2, running(Some(4), 0));
        busy.pending = vec![MailId::new(10)];
        let mut idle = worker(3, running(None, 0));
        idle.pending = vec![MailId::new(11)];
        let mut stopped = worker(4, Run::Stopped);
        stopped.started_by = None;
        stopped.pending = vec![MailId::new(12), MailId::new(13)];
        let mut unconfirmed = worker(5, Run::Unconfirmed);
        unconfirmed.pending = vec![MailId::new(14)];
        let mut all = facts(vec![busy, idle, stopped, unconfirmed]);
        all.human_pending = vec![MailId::new(15)];

        let mail = |id: u64| {
            waiting(&all)
                .into_iter()
                .find(|item| item.subject == Subject::Mail(MailId::new(id)))
                .map(|item| (item.reason, item.party))
                .unwrap()
        };
        let p = |id: u64| Party::Participant(ParticipantId::new(id));
        assert_eq!(mail(10), (Reason::QueuedBehind(TurnId::new(4)), p(2)));
        assert_eq!(mail(11), (Reason::ToBeOffered, Party::Descant));
        assert_eq!(mail(12), (Reason::RecipientStopped, p(1)));
        assert_eq!(mail(14), (Reason::RecipientStopped, p(1)));
        assert_eq!(mail(15), (Reason::UnreadByHuman, p(1)));

        let view = waiting(&all);
        let stopped = view
            .iter()
            .find(|item| item.subject == Subject::Worker(ParticipantId::new(4)))
            .unwrap();
        assert_eq!(
            stopped.reason,
            Reason::Stopped {
                why: "the process exited".into(),
                pending: 2
            }
        );
        assert!(view.iter().any(
            |item| item.subject == Subject::Worker(ParticipantId::new(5))
                && matches!(item.reason, Reason::Unconfirmed { .. })
        ));
        // Every mail is named once.
        assert_eq!(
            view.iter()
                .filter(|item| matches!(item.subject, Subject::Mail(_)))
                .count(),
            6
        );
    }

    /// CHG-001: a held worker waits on its starter, or on the Human when the starter is a
    /// worker that does not run; its mail waits on the same, offered to no one, running or not.
    #[test]
    fn a_held_worker_and_its_mail_wait_on_whoever_may_retry_it() {
        let p = |id: u64| Party::Participant(ParticipantId::new(id));
        let mut starter = worker(5, running(None, 0));
        let mut held = worker(2, running(None, 0));
        held.started_by = Some(ParticipantId::new(5));
        held.held = Some(1);
        held.pending = vec![MailId::new(20)];
        let view = waiting(&facts(vec![held.clone(), starter.clone()]));
        assert_eq!(view[0].subject, Subject::Worker(ParticipantId::new(2)));
        assert_eq!(view[0].reason, Reason::Held { retries: 1 });
        assert_eq!(view[0].party, p(5));
        assert_eq!(view[1].reason, Reason::RecipientHeld);
        assert_eq!(view[1].party, p(5));

        starter.run = Run::Stopped;
        held.run = Run::Stopped;
        let view = waiting(&facts(vec![held.clone(), starter]));
        assert_eq!(view[0].reason, Reason::Held { retries: 1 });
        assert_eq!(view[0].party, p(1));
        assert_eq!(view[1].party, p(1));

        // Started by the Human: the Human.
        held.started_by = None;
        let view = waiting(&facts(vec![held]));
        assert_eq!(view[0].party, p(1));
    }

    #[test]
    fn every_reason_has_words_and_a_code() {
        let turn = TurnId::new(1);
        for reason in [
            Reason::UnreadByHuman,
            Reason::ToBeOffered,
            Reason::QueuedBehind(turn),
            Reason::RecipientStopped,
            Reason::InTurn(turn),
            Reason::Working(turn),
            Reason::Silent {
                turn,
                quiet_secs: 50,
            },
            Reason::Stopped {
                why: "x".into(),
                pending: 1,
            },
            Reason::Unconfirmed { why: "x".into() },
            Reason::Woken,
            Reason::WokenUnconfirmed { why: "x".into() },
            Reason::AfterTurn,
            Reason::NotWoken(NotWoken::NoWaiter),
            Reason::NotWoken(NotWoken::WakesSpent),
            Reason::NotWoken(NotWoken::Unknown),
            Reason::Held { retries: 1 },
            Reason::RecipientHeld,
        ] {
            assert_ne!(reason.to_string(), "");
            assert_ne!(reason.code(), "");
        }
    }

    #[test]
    fn the_humans_mail_waits_as_its_session_does() {
        let reason = |session: Option<Attending>| {
            let mut all = facts(Vec::new());
            all.human_pending = vec![MailId::new(1)];
            all.human_offered = Some((TurnId::new(3), vec![MailId::new(2)]));
            all.session = session;
            let view = waiting(&all);
            assert_eq!(
                view[0],
                WaitingItem {
                    subject: Subject::Mail(MailId::new(2)),
                    reason: Reason::InTurn(TurnId::new(3)),
                    party: Party::Participant(HUMAN),
                }
            );
            view[1].reason.clone()
        };
        assert_eq!(reason(None), Reason::UnreadByHuman);
        assert_eq!(reason(Some(Attending::Busy)), Reason::AfterTurn);
        assert_eq!(reason(Some(Attending::Woken)), Reason::Woken);
        assert_eq!(
            reason(Some(Attending::WokenUnconfirmed("exit 1".into()))),
            Reason::WokenUnconfirmed {
                why: "exit 1".into()
            }
        );
        assert_eq!(
            reason(Some(Attending::NoWaiter)),
            Reason::NotWoken(NotWoken::NoWaiter)
        );
        assert_eq!(
            reason(Some(Attending::WakesSpent)),
            Reason::NotWoken(NotWoken::WakesSpent)
        );
        assert_eq!(
            reason(Some(Attending::Unknown)),
            Reason::NotWoken(NotWoken::Unknown)
        );
    }
}
