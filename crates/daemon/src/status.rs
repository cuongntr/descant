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
    CandidateStatus, LeaseStatus, MailPage, MailState, MailStatus, OpenAssignment,
    ParticipantState, ParticipantStatus, RefusalEntry, Status, TeamStatus, TeamWork, WaitingEntry,
    WaitingSubject,
};
use descant_store::{OpenMail, OpenState, OpenWork, Participant, TeamView};

use crate::calls::{TeamFacts, WorkFacts};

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
                    work: None,
                },
                Some(view) => {
                    let mut status = open_team(team.name, team.score, &view, team.session, heard);
                    // Its work after its mail and workers; a conversation-only team has none.
                    if let Some(work) = team.work {
                        status.waiting.extend(work_entries(&work));
                        status.work = Some(TeamWork {
                            assignments: work.open.into_iter().map(open_assignment).collect(),
                        });
                    }
                    status
                }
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
        participants.push(participant_status(p, state));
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
        work: None,
    }
}

/// An open assignment as `status` and `view` give it.
fn open_assignment(work: OpenWork) -> OpenAssignment {
    OpenAssignment {
        assignment: work.id.get(),
        state: work.state.into(),
        writable: work.writable,
        assignee: work.assignee.map(ParticipantId::get),
        lease: work
            .lease
            .map(|(lease, state, holder, isolation)| LeaseStatus {
                lease: lease.get(),
                state: state.name().to_owned(),
                holder: holder.get(),
                isolation,
            }),
        candidate: work.candidate.map(|c| CandidateStatus {
            candidate: c.n,
            commit: c.commit.as_str().to_owned(),
            outside: c.outside,
            contested: c.contested,
            contested_paths: c.contested_paths,
        }),
        verification: work.run.map(crate::work::run_status),
    }
}

fn participant_status(p: &Participant, state: ParticipantState) -> ParticipantStatus {
    ParticipantStatus {
        participant: p.id.get(),
        role: p.role.to_string(),
        state,
        agent: p.agent.clone(),
        isolation: p.isolation.clone(),
        started_by: p.started_by.map(ParticipantId::get),
        held: p.held,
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

/// The waiting items of a team's work, after its mail and workers: each assignment with the
/// lease it holds, and each lease with its assignment (FEAT-004 design, "The waiting view").
fn work_entries(work: &WorkFacts) -> Vec<WaitingEntry> {
    waiting::work(&work.assignments, &work.leases)
        .iter()
        .map(|item| {
            let mut entry = waiting_entry(item);
            match item.subject {
                Subject::Assignment(a) => {
                    entry.lease = work
                        .leases
                        .iter()
                        .find(|l| l.assignment == a)
                        .map(|l| l.id.get());
                }
                Subject::Lease(lease) => {
                    entry.assignment = work
                        .leases
                        .iter()
                        .find(|l| l.id == lease)
                        .map(|l| l.assignment.get());
                }
                Subject::Mail(_) | Subject::Worker(_) => {}
            }
            if let Party::Roles(right) = item.party {
                entry.roles = work.roles.get(&right).cloned().unwrap_or_default();
            }
            entry
        })
        .collect()
}

/// The entry of `item`: what waits, why, and who must act; the roles a right names are added
/// by the caller, which knows the team's score.
fn waiting_entry(item: &WaitingItem) -> WaitingEntry {
    let mut entry = WaitingEntry {
        subject: match item.subject {
            Subject::Mail(_) => WaitingSubject::Mail,
            Subject::Worker(_) => WaitingSubject::Worker,
            Subject::Assignment(_) => WaitingSubject::Assignment,
            Subject::Lease(_) => WaitingSubject::Lease,
        },
        mail: None,
        worker: None,
        assignment: None,
        lease: None,
        reason: item.reason.code().to_owned(),
        detail: item.reason.to_string(),
        party: None,
        right: None,
        roles: Vec::new(),
    };
    match item.subject {
        Subject::Mail(mail) => entry.mail = Some(mail.get()),
        Subject::Worker(worker) => entry.worker = Some(worker.get()),
        Subject::Assignment(a) => entry.assignment = Some(a.get()),
        Subject::Lease(lease) => entry.lease = Some(lease.get()),
    }
    match item.party {
        Party::Participant(p) => entry.party = Some(p.get()),
        Party::Roles(right) => entry.right = Some(right.name().to_owned()),
        Party::Descant => {}
    }
    entry
}
