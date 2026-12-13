//! Assignments, leases, candidates, verification runs and their events (FEAT-004 design, "Data
//! model and migration"), under the store's write rule for work: a transition is written only
//! if the assignment is still in the state the call decided it on, and its state, event, lease
//! change, candidate or run, and notices are written in one transaction, all or nothing.
//!
//! Every read the views make is per team, from a partial index, with a limit.

use std::collections::BTreeSet;

use descant_domain::assignment::{
    Assignment, CommitId, Event, Handback, Holder, Lease, LeaseChange, LeaseState, Scope, State,
    Transition, Work, WorkRefusal,
};
use descant_domain::ids::{
    AssignmentId, EventId, LeaseId, MailId, ParticipantId, ParticipantKind, RunId, TeamId,
};
use descant_domain::mail::Body;
use descant_domain::score::Isolation;
use descant_domain::waiting::{AssignmentFacts, LeaseFacts};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::codec::{self, sql};
use crate::read::{all, first};
use crate::{Store, StoreError};

/// The most assignments a list or a waiting view reads at once.
pub const ASSIGNMENT_PAGE: u32 = 200;

/// A team to found with [`Store::found_team_in`].
#[derive(Debug, Clone, Copy)]
pub struct NewTeam<'a> {
    /// Its name.
    pub name: &'a str,
    /// The score's name.
    pub score: &'a str,
    /// The score's text.
    pub score_text: &'a str,
    /// Its prompt files' texts, as JSON text, when it has any.
    pub prompts: Option<&'a str>,
    /// The founder's role, which the Human's participant takes.
    pub founder: &'a str,
    /// The directory its workers run in.
    pub directory: &'a str,
    /// For a team with work rules, its repository: `(top directory, common Git directory)`.
    pub repository: Option<(&'a str, &'a str)>,
}

/// An assignment to create.
#[derive(Debug, Clone)]
pub struct NewAssignment<'a> {
    /// Its team.
    pub team: TeamId,
    /// Who creates it.
    pub creator: ParticipantId,
    /// What it asks for, in words.
    pub outcome: &'a Body,
    /// The commit it starts from.
    pub base: &'a CommitId,
    /// Read-only, or writable within a scope.
    pub work: &'a Work,
}

/// What a verification run's end records.
#[derive(Debug, Clone, Default)]
pub struct RunEnd<'a> {
    /// The command's exit code, when it exited.
    pub exit_code: Option<i32>,
    /// Whether ignored files were kept in the verification copy.
    pub keep_ignored: Option<bool>,
    /// The file its output went to.
    pub log: Option<&'a str>,
    /// Why it is undefined or untrustworthy, in words.
    pub detail: Option<&'a str>,
}

/// A transition to write.
#[derive(Debug, Clone)]
pub struct Write<'a> {
    /// The assignment's team.
    pub team: TeamId,
    /// The assignment.
    pub assignment: AssignmentId,
    /// The participant that acts; `None` for Descant.
    pub actor: Option<ParticipantId>,
    /// Who sends its notices: the actor when `None`; the requester for a verification's result
    /// (D-014).
    pub sender: Option<ParticipantId>,
    /// The state the transition was decided on.
    pub read: State,
    /// What `domain` decided.
    pub transition: &'a Transition,
    /// For a writable dispatch, the preparing lease it makes live; for a writable handback, the
    /// caller's live lease, which must still be live.
    pub lease: Option<LeaseId>,
    /// For a writable handback, the ref its candidate was fetched into.
    pub reference: Option<&'a str>,
    /// For a verification's end, what it records.
    pub run_end: Option<RunEnd<'a>>,
}

/// An assignment, with what the lists show of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignmentEntry {
    /// The assignment.
    pub assignment: Assignment,
    /// What it asks for.
    pub outcome: Body,
    /// When it was created.
    pub created_at: i64,
}

/// One recorded transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEntry {
    /// Its id.
    pub id: EventId,
    /// Who acted; `None` for Descant.
    pub actor: Option<ParticipantId>,
    /// When.
    pub at: i64,
    /// Its kind ([`Event::kind`]).
    pub kind: String,
    /// Its details as JSON text, which may hold what participants wrote.
    pub details: Body,
}

/// A verification run, as the queue and the views read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Its id.
    pub id: RunId,
    /// Its team.
    pub team: TeamId,
    /// The assignment of its candidate.
    pub assignment: AssignmentId,
    /// The commit it runs on.
    pub commit: CommitId,
    /// Who gets its result.
    pub requester: ParticipantId,
    /// `queued`, `running`, or how it ended.
    pub state: String,
}

/// A verification run whole, as `assignments` and `verification.log` show it: its result never
/// without its commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEntry {
    /// What the queue reads of it.
    pub run: Run,
    /// The command's exit code, when it exited.
    pub exit_code: Option<i32>,
    /// Whether ignored files were kept, once it ran.
    pub keep_ignored: Option<bool>,
    /// The file its output went to, once it ran.
    pub log: Option<String>,
    /// Why it is undefined or untrustworthy, in words.
    pub detail: Option<String>,
}

/// The most runs an assignment's view gives.
const RUN_PAGE: u32 = 1_000;

/// The most contested paths `status` and `view` name of a candidate; the count says how many
/// there are.
pub const CONTESTED_SHOWN: u32 = 10;

/// An open assignment as `status` and `view` show it (FEAT-004/WP-015): the lease it holds, its
/// latest candidate and its latest verification run, each by what the team's views name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWork {
    /// Its id.
    pub id: AssignmentId,
    /// Its state, not final.
    pub state: State,
    /// Whether its assignee writes commits.
    pub writable: bool,
    /// Its assignee, once dispatched.
    pub assignee: Option<ParticipantId>,
    /// The preparing or live lease it holds: its id, state, holder and level.
    pub lease: Option<(LeaseId, LeaseState, ParticipantId, String)>,
    /// Its latest candidate.
    pub candidate: Option<CandidateEntry>,
    /// Its latest verification run, of whichever candidate.
    pub run: Option<RunEntry>,
}

/// A candidate as `status` and `view` show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateEntry {
    /// Its number, from 1 per assignment.
    pub n: u32,
    /// Its commit.
    pub commit: CommitId,
    /// How many of its paths are outside the assignment's scope.
    pub outside: u32,
    /// How many of those are contested: changed by another open candidate too.
    pub contested: u32,
    /// The first [`CONTESTED_SHOWN`] contested paths, in order.
    pub contested_paths: Vec<String>,
}

impl Store {
    /// Founds a team as [`Store::found_team_with_prompts`] does, recording the repository a team
    /// with work rules works in: its top directory and common Git directory, in the same
    /// transaction.
    ///
    /// # Errors
    ///
    /// As [`Store::found_team`].
    pub fn found_team_in(
        &mut self,
        new: &NewTeam<'_>,
    ) -> Result<(TeamId, ParticipantId), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let team = crate::insert_team(&tx, new.name, new.score, new.score_text, new.directory)?;
        tx.execute(
            "UPDATE team SET prompts = ?2 WHERE id = ?1",
            (sql(team.get())?, new.prompts),
        )?;
        if let Some((top, git_dir)) = new.repository {
            tx.execute(
                "UPDATE team SET repository = ?2, git_dir = ?3 WHERE id = ?1",
                (sql(team.get())?, top, git_dir),
            )?;
        }
        let human = crate::insert_participant(&tx, team, new.founder, ParticipantKind::Human)?;
        tx.commit()?;
        Ok((team, human))
    }

    /// The open assignments `assignee` holds in `team`, with their dispatchers, oldest first: those a
    /// held worker's alert names (FEAT-004 design, "Failed turns reported upward").
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn open_assignments_of(
        &self,
        team: TeamId,
        assignee: ParticipantId,
    ) -> Result<Vec<(AssignmentId, Option<ParticipantId>)>, StoreError> {
        all(
            &self.conn,
            "SELECT id, dispatcher FROM assignment INDEXED BY assignment_open
             WHERE team = ?1 AND closed_at IS NULL AND assignee = ?2 ORDER BY id LIMIT ?3",
            (sql(team.get())?, sql(assignee.get())?, ASSIGNMENT_PAGE),
            |row| {
                Ok((
                    AssignmentId::new(codec::id(row.get(0)?)?),
                    row.get::<_, Option<i64>>(1)?
                        .map(|p| codec::id(p).map(ParticipantId::new))
                        .transpose()?,
                ))
            },
        )
    }

    /// The repository a team works in, `(top directory, common Git directory)`; `None` for a
    /// conversation-only team.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn team_repository(&self, team: TeamId) -> Result<Option<(String, String)>, StoreError> {
        let found = first(
            &self.conn,
            "SELECT repository, git_dir FROM team WHERE id = ?1",
            [sql(team.get())?],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            },
        )?;
        Ok(match found {
            Some((Some(top), Some(git_dir))) => Some((top, git_dir)),
            Some(_) | None => None,
        })
    }

    /// Records the directory of a writer's working copy.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when the participant is not a worker; [`StoreError::Database`].
    pub fn set_copy(&mut self, worker: ParticipantId, copy: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET copy = ?2 WHERE id = ?1 AND kind = 'worker'",
            (sql(worker.get())?, copy),
        )?;
        crate::one_worker(changed, worker)
    }

    /// The directory of a writer's working copy, if it has one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn copy_of(&self, participant: ParticipantId) -> Result<Option<String>, StoreError> {
        Ok(first(
            &self.conn,
            "SELECT copy FROM participant WHERE id = ?1",
            [sql(participant.get())?],
            |row| Ok(row.get::<_, Option<String>>(0)?),
        )?
        .flatten())
    }

    /// Creates an assignment, with its `created` event, in one transaction.
    ///
    /// # Errors
    ///
    /// [`StoreError::TeamClosed`] for a closed team; [`StoreError::NotInTeam`] when the creator
    /// is not of the team; [`StoreError::Database`].
    pub fn create_assignment(
        &mut self,
        new: &NewAssignment<'_>,
    ) -> Result<(AssignmentId, EventId), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        team_open(&tx, new.team)?;
        if member_team(&tx, new.creator)? != Some(new.team) {
            return Err(StoreError::NotInTeam);
        }
        let writable = matches!(new.work, Work::Writable(_));
        tx.execute(
            "INSERT INTO assignment (team, creator, outcome, base, writable, state)
             VALUES (?1, ?2, ?3, ?4, ?5, 'created')",
            (
                sql(new.team.get())?,
                sql(new.creator.get())?,
                new.outcome.as_str(),
                new.base.as_str(),
                writable,
            ),
        )?;
        let id = AssignmentId::new(codec::id(tx.last_insert_rowid())?);
        if let Work::Writable(scope) = new.work {
            for path in scope.paths() {
                tx.execute(
                    "INSERT INTO scope_path (assignment, path) VALUES (?1, ?2)",
                    (sql(id.get())?, path.as_str()),
                )?;
            }
        }
        crate::crash_point("assignment");
        let event = insert_event(&tx, id, Some(new.creator), &Event::Created)?;
        tx.commit()?;
        Ok((id, event))
    }

    /// Takes a preparing lease for a writable dispatch of a created assignment, if `domain`
    /// allows it among the team's holding leases, in one transaction that writes nothing else.
    ///
    /// # Errors
    ///
    /// [`StoreError::Work`] with `writer_busy`, `scope_conflict` or `writer_limit`;
    /// [`StoreError::Stale`] when the assignment is no longer created or is not writable;
    /// [`StoreError::Database`].
    pub fn take_lease(
        &mut self,
        team: TeamId,
        assignment: AssignmentId,
        holder: ParticipantId,
        level: Isolation,
        max_writers: u32,
    ) -> Result<LeaseId, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        team_open(&tx, team)?;
        let a = read_assignment(&tx, team, assignment)?
            .ok_or(StoreError::UnknownAssignment(assignment))?;
        let Work::Writable(scope) = &a.work else {
            return Err(StoreError::Stale("the assignment is read-only".into()));
        };
        if a.state != State::Created {
            return Err(StoreError::Stale(format!("the assignment is {}", a.state)));
        }
        let holding = holding_leases(&tx, team)?;
        descant_domain::assignment::take_lease(&holding, holder, scope, level, max_writers)
            .map_err(StoreError::Work)?;
        tx.execute(
            "INSERT INTO lease (team, assignment, holder, level, state)
             VALUES (?1, ?2, ?3, ?4, 'preparing')",
            (
                sql(team.get())?,
                sql(assignment.get())?,
                sql(holder.get())?,
                level.name(),
            ),
        )?;
        let lease = LeaseId::new(codec::id(tx.last_insert_rowid())?);
        // The lease a reclaim superseded on this assignment now has its successor.
        tx.execute(
            "UPDATE lease SET superseded_by = ?2
             WHERE assignment = ?1 AND state = 'superseded' AND superseded_by IS NULL",
            (sql(assignment.get())?, sql(lease.get())?),
        )?;
        crate::crash_point("take_lease");
        tx.commit()?;
        Ok(lease)
    }

    /// Writes a transition `domain` decided, under the write rule: the assignment is still in
    /// the state the call read; a writable dispatch's lease is still preparing and its
    /// assignee's; a writable handback's lease is still live and the caller's. Its state, its
    /// event, its lease change, its candidate or verification run, and one notice per
    /// recipient, as mail naming the event, are written in one transaction.
    ///
    /// # Errors
    ///
    /// [`StoreError::Stale`] when the rule refuses it, and nothing is written;
    /// [`StoreError::UnknownAssignment`], [`StoreError::TeamClosed`], [`StoreError::Database`].
    pub fn write_transition(&mut self, w: &Write<'_>) -> Result<EventId, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let event = write_transition(&tx, w)?;
        tx.commit()?;
        Ok(event)
    }

    /// An assignment of `team`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] for a row this binary cannot read; [`StoreError::Database`].
    pub fn assignment(
        &self,
        team: TeamId,
        id: AssignmentId,
    ) -> Result<Option<Assignment>, StoreError> {
        read_assignment(&self.conn, team, id)
    }

    /// Assignment `id` of `team` with what it asks for and when it was created; `None` when the
    /// team has no such assignment.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn assignment_entry(
        &self,
        team: TeamId,
        id: AssignmentId,
    ) -> Result<Option<AssignmentEntry>, StoreError> {
        let Some(assignment) = read_assignment(&self.conn, team, id)? else {
            return Ok(None);
        };
        let row = first(
            &self.conn,
            "SELECT outcome, created_at FROM assignment WHERE id = ?1",
            [sql(id.get())?],
            |row| Ok((Body::new(row.get::<_, String>(0)?), row.get::<_, i64>(1)?)),
        )?;
        Ok(row.map(|(outcome, created_at)| AssignmentEntry {
            assignment,
            outcome,
            created_at,
        }))
    }

    /// The notice of `event` to `recipient`, if one was written.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn notice_of(
        &self,
        event: EventId,
        recipient: ParticipantId,
    ) -> Result<Option<MailId>, StoreError> {
        first(
            &self.conn,
            "SELECT id FROM mail WHERE event = ?1 AND recipient = ?2",
            (sql(event.get())?, sql(recipient.get())?),
            |row| Ok(MailId::new(codec::id(row.get(0)?)?)),
        )
    }

    /// A team's assignments, newest first, at most `limit`; only the open ones when `open`.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn assignments(
        &self,
        team: TeamId,
        open: bool,
        limit: u32,
    ) -> Result<Vec<AssignmentEntry>, StoreError> {
        let query = if open {
            "SELECT id, outcome, created_at FROM assignment INDEXED BY assignment_open
             WHERE team = ?1 AND closed_at IS NULL ORDER BY id DESC LIMIT ?2"
        } else {
            "SELECT id, outcome, created_at FROM assignment
             WHERE team = ?1 ORDER BY id DESC LIMIT ?2"
        };
        let rows = all(&self.conn, query, (sql(team.get())?, limit), |row| {
            Ok((
                AssignmentId::new(codec::id(row.get(0)?)?),
                Body::new(row.get::<_, String>(1)?),
                row.get::<_, i64>(2)?,
            ))
        })?;
        rows.into_iter()
            .map(|(id, outcome, created_at)| {
                let assignment = read_assignment(&self.conn, team, id)?
                    .ok_or_else(|| StoreError::Corrupt(format!("assignment {}", id.get())))?;
                Ok(AssignmentEntry {
                    assignment,
                    outcome,
                    created_at,
                })
            })
            .collect()
    }

    /// An assignment's history, oldest first, at most `limit` events.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn events(
        &self,
        assignment: AssignmentId,
        limit: u32,
    ) -> Result<Vec<EventEntry>, StoreError> {
        all(
            &self.conn,
            "SELECT id, actor, at, kind, details FROM assignment_event
             WHERE assignment = ?1 ORDER BY id LIMIT ?2",
            (sql(assignment.get())?, limit),
            |row| {
                Ok(EventEntry {
                    id: EventId::new(codec::id(row.get(0)?)?),
                    actor: row
                        .get::<_, Option<i64>>(1)?
                        .map(|p| codec::id(p).map(ParticipantId::new))
                        .transpose()?,
                    at: row.get(2)?,
                    kind: row.get(3)?,
                    details: Body::new(row.get::<_, String>(4)?),
                })
            },
        )
    }

    /// The team's leases that hold their scope: preparing or live.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn holding_leases(&self, team: TeamId) -> Result<Vec<Lease>, StoreError> {
        holding_leases(&self.conn, team)
    }

    /// Every preparing lease of every team: at daemon start, each is released.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn preparing_leases(&self) -> Result<Vec<(TeamId, Lease)>, StoreError> {
        let rows = all(
            &self.conn,
            "SELECT team, id FROM lease WHERE state = 'preparing' ORDER BY id",
            [],
            |row| {
                Ok((
                    TeamId::new(codec::id(row.get(0)?)?),
                    LeaseId::new(codec::id(row.get(1)?)?),
                ))
            },
        )?;
        rows.into_iter()
            .map(|(team, id)| Ok((team, lease_by_id(&self.conn, id)?)))
            .collect()
    }

    /// The lease `id`, whatever its state.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when there is none, or for a row this binary cannot read;
    /// [`StoreError::Database`].
    pub fn lease(&self, id: LeaseId) -> Result<Lease, StoreError> {
        lease_by_id(&self.conn, id)
    }

    /// The latest lease `holder` was given on `assignment`, whatever its state.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn latest_lease(
        &self,
        assignment: AssignmentId,
        holder: ParticipantId,
    ) -> Result<Option<Lease>, StoreError> {
        let id = first(
            &self.conn,
            "SELECT id FROM lease WHERE assignment = ?1 AND holder = ?2 ORDER BY id DESC LIMIT 1",
            (sql(assignment.get())?, sql(holder.get())?),
            |row| Ok(LeaseId::new(codec::id(row.get(0)?)?)),
        )?;
        id.map(|id| lease_by_id(&self.conn, id)).transpose()
    }

    /// The paths changed by the latest candidates of the team's other handed-back
    /// assignments: a path outside a scope among them is contested.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn open_candidate_paths(
        &self,
        team: TeamId,
        except: AssignmentId,
    ) -> Result<BTreeSet<String>, StoreError> {
        let paths = all(
            &self.conn,
            "SELECT cp.path FROM assignment a INDEXED BY assignment_open
             JOIN candidate c ON c.assignment = a.id
                 AND c.n = (SELECT max(n) FROM candidate WHERE assignment = a.id)
             JOIN candidate_path cp ON cp.candidate = c.id
             WHERE a.team = ?1 AND a.closed_at IS NULL AND a.state = 'handed_back' AND a.id != ?2",
            (sql(team.get())?, sql(except.get())?),
            |row| Ok(row.get::<_, String>(0)?),
        )?;
        Ok(paths.into_iter().collect())
    }

    /// The contested paths of an assignment's candidate number `n`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn contested_paths(
        &self,
        assignment: AssignmentId,
        n: u32,
    ) -> Result<Vec<String>, StoreError> {
        all(
            &self.conn,
            "SELECT cp.path FROM candidate c JOIN candidate_path cp ON cp.candidate = c.id
             WHERE c.assignment = ?1 AND c.n = ?2 AND cp.contested = 1 ORDER BY cp.path",
            (sql(assignment.get())?, n),
            |row| Ok(row.get::<_, String>(0)?),
        )
    }

    /// Whether a run of `commit` for `assignment`'s candidates passed.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn passed(&self, assignment: AssignmentId, commit: &CommitId) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM verification v JOIN candidate c ON c.id = v.candidate
                 WHERE c.assignment = ?1 AND v.commit_id = ?2 AND v.state = 'passed')",
            )?
            .query_row((sql(assignment.get())?, commit.as_str()), |row| row.get(0))?)
    }

    /// The id the next verification run will have: `domain` names it in the event that queues
    /// it. One writer, so it is still free when the event is written.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn next_run_id(&self) -> Result<RunId, StoreError> {
        let next: i64 = self.conn.query_row(
            "SELECT coalesce(max(id), 0) + 1 FROM verification",
            [],
            |row| row.get(0),
        )?;
        Ok(RunId::new(codec::id(next)?))
    }

    /// A team's queued and running verification runs, oldest first.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn pending_runs(&self, team: TeamId) -> Result<Vec<Run>, StoreError> {
        runs(
            &self.conn,
            "WHERE v.team = ?1 AND v.state IN ('queued', 'running')",
            Some(team),
        )
    }

    /// Every run found running: at daemon start, each is recorded untrustworthy.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn running_runs(&self) -> Result<Vec<Run>, StoreError> {
        runs(&self.conn, "WHERE v.state = 'running'", None)
    }

    /// The teams with a queued run, for the queue to take up at daemon start.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn teams_with_queued_runs(&self) -> Result<Vec<TeamId>, StoreError> {
        all(
            &self.conn,
            "SELECT DISTINCT team FROM verification WHERE state IN ('queued', 'running')
             ORDER BY team",
            [],
            |row| Ok(TeamId::new(codec::id(row.get(0)?)?)),
        )
    }

    /// An assignment's runs, oldest first, at most [`RUN_PAGE`].
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn runs_of(&self, assignment: AssignmentId) -> Result<Vec<RunEntry>, StoreError> {
        let query = format!("{RUN_ENTRY} WHERE c.assignment = ?1 ORDER BY v.id LIMIT {RUN_PAGE}");
        all(&self.conn, &query, [sql(assignment.get())?], run_entry)
    }

    /// One run, whatever its team.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn run(&self, run: RunId) -> Result<Option<RunEntry>, StoreError> {
        let query = format!("{RUN_ENTRY} WHERE v.id = ?1");
        first(&self.conn, &query, [sql(run.get())?], run_entry)
    }

    /// Marks a queued run running, its output going to `log`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Stale`] when it is not queued; [`StoreError::Database`].
    pub fn start_run(&mut self, run: RunId, log: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE verification SET state = 'running', started_at = unixepoch(), log = ?2
             WHERE id = ?1 AND state = 'queued'",
            (sql(run.get())?, log),
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(StoreError::Stale(format!(
                "run {} is not queued",
                run.get()
            )))
        }
    }

    /// Whether a participant, for a reclaim, is the Human, a running worker (a process or a
    /// credential recorded), or a stopped one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when there is no such participant; [`StoreError::Database`].
    pub fn holder(&self, participant: ParticipantId) -> Result<Holder, StoreError> {
        let found = first(
            &self.conn,
            "SELECT kind, pid IS NOT NULL OR credential_hash IS NOT NULL FROM participant
             WHERE id = ?1",
            [sql(participant.get())?],
            |row| {
                Ok((
                    codec::kind_from_sql(&row.get::<_, String>(0)?)?,
                    row.get(1)?,
                ))
            },
        )?;
        match found {
            Some((ParticipantKind::Human, _)) => Ok(Holder::Human),
            Some((ParticipantKind::Worker, true)) => Ok(Holder::RunningWorker),
            Some((ParticipantKind::Worker, false)) => Ok(Holder::StoppedWorker),
            None => Err(StoreError::Corrupt(format!(
                "no participant {}",
                participant.get()
            ))),
        }
    }

    /// What the waiting view needs of every open assignment of a team, however many, and of its
    /// holding leases: the view names each non-final one (REQ-024), so it reads them all, from
    /// the partial index of open assignments.
    ///
    /// # Errors
    ///
    /// As [`Store::assignment`].
    pub fn work_waiting(
        &self,
        team: TeamId,
    ) -> Result<(Vec<AssignmentFacts>, Vec<LeaseFacts>), StoreError> {
        let assignments = all(
            &self.conn,
            "SELECT a.id, a.state, a.assignee,
                    p.kind = 'worker' AND p.pid IS NULL AND p.credential_hash IS NULL,
                    coalesce((SELECT max(id) FROM assignment_event
                              WHERE assignment = a.id AND kind = 'asked'), 0)
                      > coalesce((SELECT max(id) FROM assignment_event
                                  WHERE assignment = a.id
                                    AND kind IN ('answered', 'dispatched', 'reclaimed',
                                                 'sent_back')), 0),
                    EXISTS (SELECT 1 FROM verification v JOIN candidate c ON c.id = v.candidate
                            WHERE c.assignment = a.id AND v.state IN ('queued', 'running'))
             FROM assignment a INDEXED BY assignment_open
                 LEFT JOIN participant p ON p.id = a.assignee
             WHERE a.team = ?1 AND a.closed_at IS NULL ORDER BY a.id",
            [sql(team.get())?],
            |row| {
                let assignee = row
                    .get::<_, Option<i64>>(2)?
                    .map(|p| codec::id(p).map(ParticipantId::new))
                    .transpose()?;
                let stopped: Option<bool> = row.get(3)?;
                Ok(AssignmentFacts {
                    id: AssignmentId::new(codec::id(row.get(0)?)?),
                    state: state_from_sql(&row.get::<_, String>(1)?)?,
                    assignee: assignee.map(|p| (p, stopped.unwrap_or(false))),
                    question_open: row.get(4)?,
                    verifying: row.get(5)?,
                })
            },
        )?;
        let leases = all(
            &self.conn,
            "SELECT l.id, l.state, p.kind = 'worker' AND p.pid IS NULL
                                   AND p.credential_hash IS NULL, l.assignment
             FROM lease l JOIN participant p ON p.id = l.holder
             WHERE l.team = ?1 AND l.state IN ('preparing', 'live') ORDER BY l.id",
            [sql(team.get())?],
            |row| {
                Ok(LeaseFacts {
                    id: LeaseId::new(codec::id(row.get(0)?)?),
                    assignment: AssignmentId::new(codec::id(row.get(3)?)?),
                    state: lease_state_from_sql(&row.get::<_, String>(1)?)?,
                    holder_stopped: row.get(2)?,
                })
            },
        )?;
        Ok((assignments, leases))
    }
}

impl Store {
    /// The open assignments of `team`, oldest first, each with the lease it holds, its latest
    /// candidate and its latest run, for `status` and `view`. Every one is read, as the waiting
    /// view names every one: the cost follows what is open, not the team's history (AC-018).
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] for a row this binary cannot read; [`StoreError::Database`].
    pub fn open_work(&self, team: TeamId) -> Result<Vec<OpenWork>, StoreError> {
        type Row = (OpenWork, Option<(i64, u32, String, u32, u32)>, Option<i64>);
        let rows: Vec<Row> = all(
            &self.conn,
            "SELECT a.id, a.state, a.writable, a.assignee, l.id, l.state, l.holder, l.level,
                    c.id, c.n, c.commit_id,
                    (SELECT count(*) FROM candidate_path WHERE candidate = c.id AND outside = 1),
                    (SELECT count(*) FROM candidate_path WHERE candidate = c.id AND contested = 1),
                    (SELECT max(v.id) FROM candidate vc
                         JOIN verification v INDEXED BY verification_candidate
                             ON v.candidate = vc.id
                     WHERE vc.assignment = a.id)
             FROM assignment a INDEXED BY assignment_open
                 LEFT JOIN lease l INDEXED BY lease_holding_assignment
                     ON l.assignment = a.id AND l.state IN ('preparing', 'live')
                 LEFT JOIN candidate c ON c.assignment = a.id
                     AND c.n = (SELECT max(n) FROM candidate WHERE assignment = a.id)
             WHERE a.team = ?1 AND a.closed_at IS NULL ORDER BY a.id",
            [sql(team.get())?],
            |row| {
                let lease = match row.get::<_, Option<i64>>(4)? {
                    None => None,
                    Some(id) => Some((
                        LeaseId::new(codec::id(id)?),
                        lease_state_from_sql(&row.get::<_, String>(5)?)?,
                        ParticipantId::new(codec::id(row.get(6)?)?),
                        row.get::<_, String>(7)?,
                    )),
                };
                let candidate = match row.get::<_, Option<i64>>(8)? {
                    None => None,
                    Some(id) => Some((id, row.get(9)?, row.get(10)?, row.get(11)?, row.get(12)?)),
                };
                Ok((
                    OpenWork {
                        id: AssignmentId::new(codec::id(row.get(0)?)?),
                        state: state_from_sql(&row.get::<_, String>(1)?)?,
                        writable: row.get(2)?,
                        assignee: row
                            .get::<_, Option<i64>>(3)?
                            .map(|p| codec::id(p).map(ParticipantId::new))
                            .transpose()?,
                        lease,
                        candidate: None,
                        run: None,
                    },
                    candidate,
                    row.get(13)?,
                ))
            },
        )?;
        let run_query = format!("{RUN_ENTRY} WHERE v.id = ?1");
        rows.into_iter()
            .map(|(mut work, candidate, run)| {
                if let Some((id, n, commit, outside, contested)) = candidate {
                    let contested_paths = if contested == 0 {
                        Vec::new()
                    } else {
                        all(
                            &self.conn,
                            "SELECT path FROM candidate_path
                             WHERE candidate = ?1 AND contested = 1 ORDER BY path LIMIT ?2",
                            (id, CONTESTED_SHOWN),
                            |row| Ok(row.get::<_, String>(0)?),
                        )?
                    };
                    work.candidate = Some(CandidateEntry {
                        n,
                        commit: commit_from_sql(&commit)?,
                        outside,
                        contested,
                        contested_paths,
                    });
                }
                if let Some(run) = run {
                    work.run = first(&self.conn, &run_query, [run], run_entry)?;
                }
                Ok(work)
            })
            .collect()
    }
}

#[cfg(feature = "test-hooks")]
impl Store {
    /// Writes `count` writable assignments of `team`, by `creator`, each dispatched to
    /// `assignee` and abandoned but every `open_every`th, which stays dispatched, in one
    /// transaction and outside the write rule: a long history for the store's part of AC-018.
    /// Only in a build with the `test-hooks` feature.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn record_assignments(
        &mut self,
        team: TeamId,
        creator: ParticipantId,
        assignee: ParticipantId,
        count: u32,
        open_every: u32,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (team, creator, assignee) =
            (sql(team.get())?, sql(creator.get())?, sql(assignee.get())?);
        for n in 0..count {
            let open = n % open_every.max(1) == 0;
            tx.execute(
                "INSERT INTO assignment (team, creator, outcome, base, writable, state, assignee,
                                         dispatcher, closed_at)
                 VALUES (?1, ?2, 'history', ?3, 1, ?4, ?5, ?2,
                         CASE WHEN ?6 THEN NULL ELSE unixepoch() END)",
                (
                    team,
                    creator,
                    "0".repeat(40),
                    if open { "dispatched" } else { "abandoned" },
                    assignee,
                    open,
                ),
            )?;
            let a = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO scope_path (assignment, path) VALUES (?1, ?2)",
                (a, format!("p{n}")),
            )?;
            tx.execute(
                "INSERT INTO assignment_event (assignment, actor, kind, details)
                 VALUES (?1, ?2, 'created', '{}')",
                (a, creator),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Hands back every open assignment of `team` with one candidate of three paths, one of
    /// them outside its scope and contested, and a passed verification run that `requester`
    /// asked for, in one transaction and outside the write rule: what `status` and `view` show
    /// of each, for AC-018. Gives how many were handed back. Only in a build with the
    /// `test-hooks` feature.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn record_handbacks(
        &mut self,
        team: TeamId,
        requester: ParticipantId,
    ) -> Result<usize, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (team, requester) = (sql(team.get())?, sql(requester.get())?);
        let open: Vec<i64> = tx
            .prepare("SELECT id FROM assignment WHERE team = ?1 AND closed_at IS NULL")?
            .query_map([team], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let commit = "1".repeat(40);
        for &a in &open {
            tx.execute(
                "UPDATE assignment SET state = 'handed_back' WHERE id = ?1",
                [a],
            )?;
            tx.execute(
                "INSERT INTO candidate (assignment, n, commit_id, ref) VALUES (?1, 1, ?2, ?3)",
                (a, &commit, format!("refs/descant/history/{a}/1")),
            )?;
            let candidate = tx.last_insert_rowid();
            for (path, outside) in [("a", false), ("b", false), ("shared", true)] {
                tx.execute(
                    "INSERT INTO candidate_path (candidate, path, outside, contested)
                     VALUES (?1, ?2, ?3, ?3)",
                    (candidate, path, outside),
                )?;
            }
            tx.execute(
                "INSERT INTO verification (team, candidate, commit_id, requester, state,
                                           exit_code, keep_ignored, started_at, ended_at)
                 VALUES (?1, ?2, ?3, ?4, 'passed', 0, 0, unixepoch(), unixepoch())",
                (team, candidate, &commit, requester),
            )?;
        }
        tx.commit()?;
        Ok(open.len())
    }
}

/// What closing a team did to its work (FEAT-004 design, "Closing a team with work").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkClosed {
    /// How many assignments not yet final were abandoned.
    pub abandoned: usize,
    /// How many preparing or live leases were released.
    pub released: usize,
    /// How many queued runs were cancelled.
    pub cancelled: usize,
    /// The run that was running, recorded untrustworthy, for the caller to kill.
    pub killed: Vec<RunId>,
}

/// The detail of a run the closing of its team ended.
const CLOSED_DURING_RUN: &str = "the team was closed during the run";

/// Inside the transaction that closes `team`, before it is marked closed: its running run is
/// recorded untrustworthy, keeping the log its start named, and its queued runs cancelled; then
/// every assignment not yet final is abandoned with the reason "team closed", an event each and
/// no notice, its lease released.
pub(crate) fn close_work(tx: &Connection, team: TeamId) -> Result<WorkClosed, StoreError> {
    let mut closed = WorkClosed {
        released: holding_leases(tx, team)?.len(),
        ..WorkClosed::default()
    };
    for run in runs(
        tx,
        "WHERE v.team = ?1 AND v.state IN ('queued', 'running')",
        Some(team),
    )? {
        if run.state == "queued" {
            tx.execute(
                "UPDATE verification SET state = 'cancelled', detail = ?2, ended_at = unixepoch()
                 WHERE id = ?1 AND state = 'queued'",
                (
                    sql(run.id.get())?,
                    "the team was closed before the run started",
                ),
            )?;
            closed.cancelled += 1;
            continue;
        }
        let a = read_assignment(tx, team, run.assignment)?
            .ok_or(StoreError::UnknownAssignment(run.assignment))?;
        let mut transition = descant_domain::assignment::verified(
            &a,
            run.requester,
            run.id,
            run.commit.clone(),
            descant_domain::assignment::Outcome::Untrustworthy,
        );
        // The team is closed: nobody is told.
        transition.notices.clear();
        let log: Option<String> = tx
            .prepare_cached("SELECT log FROM verification WHERE id = ?1")?
            .query_row([sql(run.id.get())?], |row| row.get(0))?;
        write_transition(
            tx,
            &Write {
                team,
                assignment: a.id,
                actor: None,
                sender: Some(run.requester),
                read: a.state,
                transition: &transition,
                lease: None,
                reference: None,
                run_end: Some(RunEnd {
                    exit_code: None,
                    keep_ignored: None,
                    log: log.as_deref(),
                    detail: Some(CLOSED_DURING_RUN),
                }),
            },
        )?;
        closed.killed.push(run.id);
    }
    let open = all(
        tx,
        "SELECT id FROM assignment INDEXED BY assignment_open
         WHERE team = ?1 AND closed_at IS NULL ORDER BY id",
        [sql(team.get())?],
        |row| Ok(AssignmentId::new(codec::id(row.get(0)?)?)),
    )?;
    let transition = descant_domain::assignment::closed_with_team();
    for id in open {
        let a = read_assignment(tx, team, id)?.ok_or(StoreError::UnknownAssignment(id))?;
        write_transition(
            tx,
            &Write {
                team,
                assignment: id,
                actor: None,
                sender: None,
                read: a.state,
                transition: &transition,
                lease: None,
                reference: None,
                run_end: None,
            },
        )?;
        crate::crash_point("close_abandoned");
        closed.abandoned += 1;
    }
    Ok(closed)
}

/// The write rule for work, and the writes, inside the caller's transaction.
fn write_transition(tx: &Connection, w: &Write<'_>) -> Result<EventId, StoreError> {
    team_open(tx, w.team)?;
    let a = read_assignment(tx, w.team, w.assignment)?
        .ok_or(StoreError::UnknownAssignment(w.assignment))?;
    if a.state != w.read {
        return Err(StoreError::Stale(format!(
            "assignment {} is {}, not {}",
            a.id.get(),
            a.state,
            w.read
        )));
    }
    let t = w.transition;
    let id = sql(a.id.get())?;
    effects(tx, w, &a)?;
    // A run's result may come after the assignment ended: it keeps the time it ended.
    tx.execute(
        "UPDATE assignment SET state = ?2,
             closed_at = CASE WHEN ?3 THEN coalesce(closed_at, unixepoch()) END,
             assignee = CASE WHEN ?4 THEN NULL ELSE assignee END
         WHERE id = ?1",
        (
            id,
            t.next.name(),
            t.next.is_final(),
            matches!(t.event, Event::Reclaimed { .. }),
        ),
    )?;
    crate::crash_point("state");
    let ended = match t.lease {
        LeaseChange::Keep => None,
        LeaseChange::Release => Some("released"),
        LeaseChange::Supersede => Some("superseded"),
    };
    if let Some(ended) = ended {
        tx.execute(
            "UPDATE lease SET state = ?2, ended_at = unixepoch()
             WHERE assignment = ?1 AND state IN ('preparing', 'live')",
            (id, ended),
        )?;
        crate::crash_point("lease");
    }
    let event = insert_event(tx, a.id, w.actor, &t.event)?;
    crate::crash_point("event");
    notices(tx, w, a.id, event)?;
    Ok(event)
}

/// What an event writes beside the assignment's state: a lease made live, a candidate, a run.
fn effects(tx: &Connection, w: &Write<'_>, a: &Assignment) -> Result<(), StoreError> {
    let id = sql(a.id.get())?;
    match &w.transition.event {
        Event::Dispatched { to, .. } => {
            if let Some(lease) = w.lease {
                lease_is(tx, lease, a.id, *to, LeaseState::Preparing)?;
                tx.execute(
                    "UPDATE lease SET state = 'live' WHERE id = ?1",
                    [sql(lease.get())?],
                )?;
            } else if matches!(a.work, Work::Writable(_)) {
                return Err(StoreError::Stale(
                    "a writable dispatch needs its lease".into(),
                ));
            }
            tx.execute(
                "UPDATE assignment SET assignee = ?2, dispatcher = ?3 WHERE id = ?1",
                (
                    id,
                    sql(to.get())?,
                    w.actor.map(|p| sql(p.get())).transpose()?,
                ),
            )?;
        }
        Event::HandedBack {
            candidate: Some(n),
            handback: Handback::Candidate { commit, paths },
        } => {
            let (Some(lease), Some(actor), Some(reference)) = (w.lease, w.actor, w.reference)
            else {
                return Err(StoreError::Stale(
                    "a writable handback needs its lease, its writer and its ref".into(),
                ));
            };
            lease_is(tx, lease, a.id, actor, LeaseState::Live)?;
            tx.execute(
                "INSERT INTO candidate (assignment, n, commit_id, ref) VALUES (?1, ?2, ?3, ?4)",
                (id, n, commit.as_str(), reference),
            )?;
            let candidate = tx.last_insert_rowid();
            crate::crash_point("candidate");
            for path in paths {
                tx.execute(
                    "INSERT INTO candidate_path (candidate, path, outside, contested)
                     VALUES (?1, ?2, ?3, ?4)",
                    (candidate, &path.path, path.outside, path.contested),
                )?;
            }
        }
        Event::VerificationQueued { run, commit } => queue_run(tx, w, id, *run, commit)?,
        Event::Verified { run, outcome, .. } => {
            let end = w.run_end.clone().unwrap_or_default();
            let changed = tx.execute(
                "UPDATE verification SET state = ?2, exit_code = ?3, keep_ignored = ?4,
                     log = ?5, detail = ?6, ended_at = unixepoch()
                 WHERE id = ?1 AND state IN ('queued', 'running') AND team = ?7
                   AND candidate IN (SELECT id FROM candidate WHERE assignment = ?8)",
                (
                    sql(run.get())?,
                    outcome.name(),
                    end.exit_code,
                    end.keep_ignored,
                    end.log,
                    end.detail,
                    sql(w.team.get())?,
                    id,
                ),
            )?;
            if changed != 1 {
                return Err(StoreError::Stale(format!("run {} has ended", run.get())));
            }
        }
        Event::LeaseReleased { lease, .. } => {
            let holder = lease_by_id(tx, *lease)?.holder;
            lease_is(tx, *lease, a.id, holder, LeaseState::Preparing)?;
        }
        // A reclaim's assignee is cleared with its state.
        Event::Reclaimed { .. }
        | Event::Created
        | Event::Asked(_)
        | Event::Answered(_)
        | Event::HandedBack { .. }
        | Event::Accepted { .. }
        | Event::SentBack(_)
        | Event::Abandoned(_) => {}
    }
    Ok(())
}

/// Queues a verification run of the candidate at `commit`, requested by the actor.
fn queue_run(
    tx: &Connection,
    w: &Write<'_>,
    id: i64,
    run: RunId,
    commit: &CommitId,
) -> Result<(), StoreError> {
    let requester = w
        .actor
        .ok_or_else(|| StoreError::Stale("a verification is requested by a participant".into()))?;
    let candidate: Option<i64> = tx
        .prepare_cached(
            "SELECT id FROM candidate WHERE assignment = ?1 AND commit_id = ?2
             ORDER BY n DESC LIMIT 1",
        )?
        .query_row((id, commit.as_str()), |row| row.get(0))
        .optional()?;
    let candidate =
        candidate.ok_or_else(|| StoreError::Stale(format!("no candidate at {commit}")))?;
    tx.execute(
        "INSERT INTO verification (id, team, candidate, commit_id, requester, state)
         VALUES (?1, ?2, ?3, ?4, ?5, 'queued')",
        (
            sql(run.get())?,
            sql(w.team.get())?,
            candidate,
            commit.as_str(),
            sql(requester.get())?,
        ),
    )?;
    Ok(())
}

/// One notice per recipient, as mail naming the event, sent by the actor or the given sender.
fn notices(
    tx: &Connection,
    w: &Write<'_>,
    assignment: AssignmentId,
    event: EventId,
) -> Result<(), StoreError> {
    let t = w.transition;
    if !t.notices.is_empty() {
        let sender = w
            .sender
            .or(w.actor)
            .ok_or_else(|| StoreError::Stale("a notice is sent by a participant".into()))?;
        let body = t.event.notice(assignment, event, w.actor);
        let kind = t.event.notice_kind().name();
        let reply_to = replied_notice(tx, assignment, t.replies_to, w.actor)?;
        for recipient in &t.notices {
            tx.prepare_cached(
                "INSERT INTO mail (team, sender, recipient, client_id, body, state, turn,
                                   redelivered, event, kind, reply_to)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'recorded', NULL, 0, ?6, ?7, ?8)",
            )?
            .execute((
                sql(w.team.get())?,
                sql(sender.get())?,
                sql(recipient.get())?,
                descant_domain::assignment::notice_client_id(event, *recipient),
                body.as_str(),
                sql(event.get())?,
                kind,
                reply_to,
            ))?;
            crate::crash_point("notice");
        }
    }
    Ok(())
}

/// The notice a transition's notices reply to (CHG-001): the latest notice of the assignment's
/// last event of kind `replies_to` that the actor received; none without one.
fn replied_notice(
    tx: &Connection,
    assignment: AssignmentId,
    replies_to: Option<&str>,
    actor: Option<ParticipantId>,
) -> Result<Option<i64>, StoreError> {
    let (Some(kind), Some(actor)) = (replies_to, actor) else {
        return Ok(None);
    };
    Ok(tx
        .prepare_cached(
            "SELECT m.id FROM mail m JOIN assignment_event e ON e.id = m.event
             WHERE e.assignment = ?1 AND e.kind = ?2 AND m.recipient = ?3
             ORDER BY e.id DESC LIMIT 1",
        )?
        .query_row((sql(assignment.get())?, kind, sql(actor.get())?), |row| {
            row.get(0)
        })
        .optional()?)
}

fn insert_event(
    tx: &Connection,
    assignment: AssignmentId,
    actor: Option<ParticipantId>,
    event: &Event,
) -> Result<EventId, StoreError> {
    tx.prepare_cached(
        "INSERT INTO assignment_event (assignment, actor, kind, details) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute((
        sql(assignment.get())?,
        actor.map(|p| sql(p.get())).transpose()?,
        event.kind(),
        event.details(),
    ))?;
    Ok(EventId::new(codec::id(tx.last_insert_rowid())?))
}

fn team_open(conn: &Connection, team: TeamId) -> Result<(), StoreError> {
    let closed: Option<bool> = conn
        .prepare_cached("SELECT closed_at IS NOT NULL FROM team WHERE id = ?1")?
        .query_row([sql(team.get())?], |row| row.get(0))
        .optional()?;
    match closed {
        Some(false) => Ok(()),
        Some(true) | None => Err(StoreError::TeamClosed),
    }
}

fn member_team(
    conn: &Connection,
    participant: ParticipantId,
) -> Result<Option<TeamId>, StoreError> {
    first(
        conn,
        "SELECT team FROM participant WHERE id = ?1",
        [sql(participant.get())?],
        |row| Ok(TeamId::new(codec::id(row.get(0)?)?)),
    )
}

/// Checks a lease is in `state`, for `assignment` and `holder`; else the write is stale.
fn lease_is(
    conn: &Connection,
    lease: LeaseId,
    assignment: AssignmentId,
    holder: ParticipantId,
    state: LeaseState,
) -> Result<(), StoreError> {
    let found = lease_by_id(conn, lease)?;
    if found.assignment == assignment && found.holder == holder && found.state == state {
        Ok(())
    } else {
        Err(StoreError::Stale(format!(
            "lease {} is {}, not {} for this assignment and holder",
            lease.get(),
            found.state.name(),
            state.name()
        )))
    }
}

fn read_assignment(
    conn: &Connection,
    team: TeamId,
    id: AssignmentId,
) -> Result<Option<Assignment>, StoreError> {
    let row = first(
        conn,
        "SELECT creator, base, writable, state, assignee, dispatcher FROM assignment
         WHERE id = ?1 AND team = ?2",
        (sql(id.get())?, sql(team.get())?),
        |row| {
            let person = |n: usize| -> Result<Option<ParticipantId>, StoreError> {
                row.get::<_, Option<i64>>(n)?
                    .map(|p| codec::id(p).map(ParticipantId::new))
                    .transpose()
            };
            Ok((
                ParticipantId::new(codec::id(row.get(0)?)?),
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, String>(3)?,
                person(4)?,
                person(5)?,
            ))
        },
    )?;
    let Some((creator, base, writable, state, assignee, dispatcher)) = row else {
        return Ok(None);
    };
    let base = commit_from_sql(&base)?;
    let work = if writable {
        Work::Writable(scope_of(conn, id)?)
    } else {
        Work::ReadOnly
    };
    let latest = first(
        conn,
        "SELECT n, commit_id FROM candidate WHERE assignment = ?1 ORDER BY n DESC LIMIT 1",
        [sql(id.get())?],
        |row| {
            Ok((
                row.get::<_, u32>(0)?,
                commit_from_sql(&row.get::<_, String>(1)?)?,
            ))
        },
    )?;
    Ok(Some(Assignment {
        id,
        creator,
        work,
        base,
        state: state_from_sql(&state)?,
        assignee,
        dispatcher,
        latest,
    }))
}

fn scope_of(conn: &Connection, assignment: AssignmentId) -> Result<Scope, StoreError> {
    let paths = all(
        conn,
        "SELECT path FROM scope_path WHERE assignment = ?1 ORDER BY path",
        [sql(assignment.get())?],
        |row| Ok(row.get::<_, String>(0)?),
    )?;
    Scope::new(paths.iter().map(String::as_str))
        .map_err(|e| StoreError::Corrupt(format!("scope of assignment {}: {e}", assignment.get())))
}

fn holding_leases(conn: &Connection, team: TeamId) -> Result<Vec<Lease>, StoreError> {
    let ids = all(
        conn,
        "SELECT id FROM lease WHERE team = ?1 AND state IN ('preparing', 'live') ORDER BY id",
        [sql(team.get())?],
        |row| Ok(LeaseId::new(codec::id(row.get(0)?)?)),
    )?;
    ids.into_iter().map(|id| lease_by_id(conn, id)).collect()
}

fn lease_by_id(conn: &Connection, id: LeaseId) -> Result<Lease, StoreError> {
    let row = first(
        conn,
        "SELECT assignment, holder, level, state FROM lease WHERE id = ?1",
        [sql(id.get())?],
        |row| {
            Ok((
                AssignmentId::new(codec::id(row.get(0)?)?),
                ParticipantId::new(codec::id(row.get(1)?)?),
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )?;
    let (assignment, holder, level, state) =
        row.ok_or_else(|| StoreError::Corrupt(format!("no lease {}", id.get())))?;
    Ok(Lease {
        id,
        assignment,
        holder,
        scope: scope_of(conn, assignment)?,
        level: Isolation::named(&level)
            .ok_or_else(|| StoreError::Corrupt(format!("lease level {level:?}")))?,
        state: lease_state_from_sql(&state)?,
    })
}

/// The query of a [`RunEntry`], before its filter.
const RUN_ENTRY: &str = "SELECT v.id, v.team, c.assignment, v.commit_id, v.requester, v.state,
     v.exit_code, v.keep_ignored, v.log, v.detail
     FROM verification v JOIN candidate c ON c.id = v.candidate";

fn run_entry(row: &rusqlite::Row<'_>) -> Result<RunEntry, StoreError> {
    Ok(RunEntry {
        run: Run {
            id: RunId::new(codec::id(row.get(0)?)?),
            team: TeamId::new(codec::id(row.get(1)?)?),
            assignment: AssignmentId::new(codec::id(row.get(2)?)?),
            commit: commit_from_sql(&row.get::<_, String>(3)?)?,
            requester: ParticipantId::new(codec::id(row.get(4)?)?),
            state: row.get(5)?,
        },
        exit_code: row.get(6)?,
        keep_ignored: row.get(7)?,
        log: row.get(8)?,
        detail: row.get(9)?,
    })
}

fn runs(conn: &Connection, filter: &str, team: Option<TeamId>) -> Result<Vec<Run>, StoreError> {
    let query = format!(
        "SELECT v.id, v.team, c.assignment, v.commit_id, v.requester, v.state
         FROM verification v JOIN candidate c ON c.id = v.candidate {filter} ORDER BY v.id"
    );
    let decode = |row: &rusqlite::Row<'_>| {
        Ok(Run {
            id: RunId::new(codec::id(row.get(0)?)?),
            team: TeamId::new(codec::id(row.get(1)?)?),
            assignment: AssignmentId::new(codec::id(row.get(2)?)?),
            commit: commit_from_sql(&row.get::<_, String>(3)?)?,
            requester: ParticipantId::new(codec::id(row.get(4)?)?),
            state: row.get(5)?,
        })
    };
    match team {
        Some(team) => all(conn, &query, [sql(team.get())?], decode),
        None => all(conn, &query, [], decode),
    }
}

fn state_from_sql(text: &str) -> Result<State, StoreError> {
    State::named(text).ok_or_else(|| StoreError::Corrupt(format!("assignment state {text:?}")))
}

fn lease_state_from_sql(text: &str) -> Result<LeaseState, StoreError> {
    LeaseState::named(text).ok_or_else(|| StoreError::Corrupt(format!("lease state {text:?}")))
}

fn commit_from_sql(text: &str) -> Result<CommitId, StoreError> {
    CommitId::new(text).ok_or_else(|| StoreError::Corrupt(format!("commit {text:?}")))
}

/// A refusal `domain` gave a store call, kept whole for the daemon's answer.
impl From<WorkRefusal> for StoreError {
    fn from(refusal: WorkRefusal) -> Self {
        Self::Work(refusal)
    }
}
