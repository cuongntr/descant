//! The waiting view (FEAT-002 design, "Waiting view"): every mail not yet acknowledged and
//! every worker that holds something up, each with why it waits and the party who must act.
//!
//! Every state is matched without a catch-all arm (`wildcard_enum_match_arm` is denied in this
//! crate), so a new state cannot be added without deciding its reason and its party.
//! Time never acknowledges or redelivers anything: a turn long without an event is shown as
//! silent, and nothing more.

use std::fmt;

use crate::ids::{MailId, ParticipantId, TurnId};

/// How long a worker's open turn may go without an event before it is shown as silent.
pub const SILENT_AFTER_SECS: u64 = 45;

/// What a team's waiting view is computed from: what the store holds of it, and what the
/// daemon knows of its running workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The Human's participant in the team.
    pub human: ParticipantId,
    /// The mail recorded for the Human, oldest first; it stays pending in Phase 1.
    pub human_pending: Vec<MailId>,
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
}

/// Who must act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Party {
    /// A participant of the team: the Human, or a worker.
    Participant(ParticipantId),
    /// Descant itself.
    Descant,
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
        items.extend(worker_items(worker, facts.human));
    }
    for &mail in &facts.human_pending {
        items.push(WaitingItem {
            subject: Subject::Mail(mail),
            reason: Reason::UnreadByHuman,
            party: Party::Participant(facts.human),
        });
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
fn worker_items(worker: &WorkerFacts, human: ParticipantId) -> Vec<WaitingItem> {
    // Whoever may stop it or start it again: its starter, and always the Human.
    let starter = Party::Participant(worker.started_by.unwrap_or(human));
    let itself = Party::Participant(worker.id);
    let why = || {
        worker
            .stopped_why
            .clone()
            .unwrap_or_else(|| "no reason was recorded".to_owned())
    };
    let decided = match worker.run {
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

impl Reason {
    /// The reason's stable name, for scripts.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnreadByHuman => "unread",
            Self::ToBeOffered => "to_be_offered",
            Self::QueuedBehind(_) => "queued",
            Self::RecipientStopped => "recipient_stopped",
            Self::InTurn(_) => "in_turn",
            Self::Working(_) => "working",
            Self::Silent { .. } => "silent",
            Self::Stopped { .. } => "stopped",
            Self::Unconfirmed { .. } => "unconfirmed",
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnreadByHuman => f.write_str("unread; `descant inbox` shows it"),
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
        }
    }

    fn facts(workers: Vec<WorkerFacts>) -> Facts {
        Facts {
            human: HUMAN,
            human_pending: Vec::new(),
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
        ] {
            assert_ne!(reason.to_string(), "");
            assert_ne!(reason.code(), "");
        }
    }
}
