//! `status` and `view` (FEAT-002 design, "Control methods" and "Waiting view"): what the store
//! holds of each open team, with what only the daemon knows of its workers (whose task runs, and how long since
//! each was heard from), and the waiting view `domain` computes from both.

use std::collections::HashMap;

use descant_domain::ids::ParticipantKind;
use descant_domain::ids::{MailId, ParticipantId, TurnId};
use descant_domain::mail;
use descant_domain::waiting::{
    self, Attending, Facts, Party, Run, Subject, WaitingItem, WorkerFacts,
};
use descant_protocol::{
    MailPage, MailState, MailStatus, ParticipantState, ParticipantStatus, RefusalEntry, Status,
    TeamStatus, WaitingEntry,
};
use descant_store::{OpenMail, OpenState, TeamView};

use crate::calls::TeamFacts;

/// The answer to `status`, given how long each running worker has been quiet, in the waiting
/// view's seconds.
pub(crate) fn status(teams: Vec<TeamFacts>, heard: &HashMap<ParticipantId, u64>) -> Status {
    Status {
        teams: teams
            .into_iter()
            .map(|team| match team.view {
                None => TeamStatus {
                    name: team.name,
                    score: team.score,
                    closed: true,
                    participants: Vec::new(),
                    mail: Vec::new(),
                    older_human_mail: false,
                    refusals: Vec::new(),
                    waiting: Vec::new(),
                },
                Some(view) => open_team(team.name, team.score, &view, team.session, heard),
            })
            .collect(),
    }
}

fn open_team(
    name: String,
    score: String,
    view: &TeamView,
    session: Option<Attending>,
    heard: &HashMap<ParticipantId, u64>,
) -> TeamStatus {
    let open_turn = |worker: ParticipantId| -> Option<TurnId> {
        view.open_turns
            .iter()
            .find(|(w, _)| *w == worker)
            .map(|(_, turn)| *turn)
    };
    // A worker whose task runs is running, whatever the store says; one with a process
    // recorded and no task is a stop that failed.
    let run = |worker: ParticipantId, process: bool| match (heard.get(&worker), process) {
        (Some(&quiet_secs), _) => Run::Running {
            open_turn: open_turn(worker),
            quiet_secs,
        },
        (None, true) => Run::Unconfirmed,
        (None, false) => Run::Stopped,
    };
    let mut human = None;
    let mut workers = Vec::new();
    let mut participants = Vec::new();
    for p in &view.participants {
        let state = match p.kind {
            ParticipantKind::Human => {
                human = Some(p.id);
                ParticipantState::Human
            }
            ParticipantKind::Worker => {
                let run = run(p.id, p.process);
                let mail_for = |state: fn(OpenState) -> bool| {
                    view.mail
                        .iter()
                        .filter(|m| m.recipient == p.id && state(m.state))
                        .map(|m| m.id)
                        .collect()
                };
                workers.push(WorkerFacts {
                    id: p.id,
                    started_by: p.started_by,
                    run,
                    stopped_why: p.stopped_why.clone(),
                    pending: mail_for(|s| s == OpenState::Recorded),
                    offered: mail_for(|s| matches!(s, OpenState::Offered(_))),
                    held: p.held,
                });
                match run {
                    Run::Running { .. } => ParticipantState::Running,
                    Run::Stopped => ParticipantState::Stopped,
                    Run::Unconfirmed => ParticipantState::Unconfirmed,
                }
            }
        };
        participants.push(ParticipantStatus {
            participant: p.id.get(),
            role: p.role.to_string(),
            state,
            agent: p.agent.clone(),
            isolation: p.isolation.clone(),
            started_by: p.started_by.map(ParticipantId::get),
        });
    }
    let waiting = match human {
        Some(human) => {
            let human_pending = view
                .mail
                .iter()
                .filter(|m| m.recipient == human && m.state == OpenState::Recorded)
                .map(|m| m.id)
                .collect();
            let mut human_offered: Option<(TurnId, Vec<_>)> = None;
            for m in view.mail.iter().filter(|m| m.recipient == human) {
                if let OpenState::Offered(turn) = m.state {
                    human_offered.get_or_insert((turn, Vec::new())).1.push(m.id);
                }
            }
            waiting::waiting(&Facts {
                human,
                human_pending,
                human_offered,
                session,
                workers,
            })
        }
        // Every team is founded with the Human in it.
        None => Vec::new(),
    };
    TeamStatus {
        name,
        score,
        closed: false,
        participants,
        mail: view.mail.iter().map(mail_status).collect(),
        older_human_mail: view.older_human_mail,
        refusals: view
            .refusals
            .iter()
            .map(|r| RefusalEntry {
                participant: r.participant.map(ParticipantId::get),
                detail: r.detail.clone(),
                at: r.at,
            })
            .collect(),
        waiting: waiting.iter().map(waiting_entry).collect(),
    }
}

fn mail_status(m: &OpenMail) -> MailStatus {
    MailStatus {
        mail: m.id.get(),
        from: m.sender.get(),
        to: m.recipient.get(),
        state: match m.state {
            OpenState::Recorded => MailState::Recorded,
            OpenState::Offered(_) => MailState::Offered,
        },
        redelivered: m.redelivered,
        kind: m.label.kind.map(Into::into),
        reply_to: m.label.reply_to.map(MailId::get),
    }
}

/// A page of a team's mail, every state, for `view`.
pub(crate) fn mail_page(team: String, page: &descant_store::MailPage) -> MailPage {
    MailPage {
        team,
        mails: page
            .mails
            .iter()
            .map(|m| MailStatus {
                mail: m.id.get(),
                from: m.sender.get(),
                to: m.recipient.get(),
                state: match m.state {
                    mail::MailState::Recorded => MailState::Recorded,
                    mail::MailState::Offered(_) => MailState::Offered,
                    mail::MailState::Acknowledged(_) => MailState::Acknowledged,
                },
                redelivered: m.redelivered,
                kind: m.label.kind.map(Into::into),
                reply_to: m.label.reply_to.map(MailId::get),
            })
            .collect(),
        older: page.older,
    }
}

fn waiting_entry(item: &WaitingItem) -> WaitingEntry {
    let (mail, worker) = match item.subject {
        Subject::Mail(mail) => (Some(mail.get()), None),
        Subject::Worker(worker) => (None, Some(worker.get())),
        // The daemon gives the view no assignment or lease before FEAT-004's status work
        // (WP-015), which adds their fields to the entry.
        Subject::Assignment(_) | Subject::Lease(_) => (None, None),
    };
    WaitingEntry {
        mail,
        worker,
        reason: item.reason.code().to_owned(),
        detail: item.reason.to_string(),
        party: match item.party {
            Party::Participant(p) => Some(p.get()),
            Party::Descant | Party::Roles(_) => None,
        },
    }
}
