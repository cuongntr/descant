//! The assignment lifecycle (FEAT-004 design, "The assignment lifecycle", "Writers' copies and
//! leases", "Acceptance").
//!
//! ```text
//! created --dispatch--> dispatched --hand_back--> handed_back --decide(accept)--> accepted
//!    |                   ^  |  |                       |
//!    |                   |  |  +--ask / answer (stays) +--decide(abandon)--> abandoned
//!    |                   |  +--abandon--> abandoned    |
//!    |                   +-------decide(send_back)-----+
//!    +--abandon--> abandoned          dispatched --reclaim--> created (lease superseded)
//! ```
//!
//! Each act is a pure function of the score, the acting participant, the assignment and the
//! facts the shell read. It answers with a [`Transition`]: the next state, the event to record,
//! who gets a notice, and what happens to the lease; or with a [`WorkRefusal`], whose
//! [`code`](WorkRefusal::code) is one of the closed list [`WorkRefusal::CODES`]. Nothing here
//! reads the store or Git: the shell gives the facts and writes the answer in one transaction.

use std::collections::BTreeSet;
use std::fmt;

use crate::authorize::Member;
use crate::ids::{AssignmentId, EventId, LeaseId, ParticipantId, ParticipantKind, RunId};
use crate::mail::{Body, MailKind};
use crate::score::{Isolation, Right, RoleName, Score};

/// Where an assignment is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    /// Created, not dispatched.
    Created,
    /// Dispatched to its assignee.
    Dispatched,
    /// Handed back, waiting for a decision.
    HandedBack,
    /// Accepted. Final.
    Accepted,
    /// Abandoned. Final.
    Abandoned,
}

impl State {
    /// Every state, in lifecycle order.
    pub const ALL: [Self; 5] = [
        Self::Created,
        Self::Dispatched,
        Self::HandedBack,
        Self::Accepted,
        Self::Abandoned,
    ];

    /// The state's stable name, as the store and the views write it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Dispatched => "dispatched",
            Self::HandedBack => "handed_back",
            Self::Accepted => "accepted",
            Self::Abandoned => "abandoned",
        }
    }

    /// The state a stored name gives.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Whether nothing can happen to the assignment any more.
    #[must_use]
    pub fn is_final(self) -> bool {
        match self {
            Self::Accepted | Self::Abandoned => true,
            Self::Created | Self::Dispatched | Self::HandedBack => false,
        }
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A full Git commit id: 40 or 64 lowercase hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommitId(String);

impl CommitId {
    /// The id, if `text` is a full commit id.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let hex = text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        (hex && matches!(text.len(), 40 | 64)).then(|| Self(text.to_owned()))
    }

    /// The id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A path of a scope: relative to the repository's top, normal, `.` for the whole repository.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopePath(String);

/// Why a text is not a [`ScopePath`], or a list not a [`Scope`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeError {
    /// A writable assignment needs at least one path.
    Empty,
    /// The path is empty, absolute, or has an empty, `.` or `..` component, or a NUL.
    NotNormal(String),
}

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str(
                "a writable assignment needs a scope: one or more paths, or `.` for all",
            ),
            Self::NotNormal(path) => write!(
                f,
                "scope path `{path}` is not a normal path relative to the repository's top: \
                 use `.` or names joined by `/`, without `..`, `.` or empty parts"
            ),
        }
    }
}

impl ScopePath {
    /// The whole repository.
    #[must_use]
    pub fn all() -> Self {
        Self(".".to_owned())
    }

    /// The path, if `text` is a normal relative path or `.`. A trailing `/` is dropped.
    ///
    /// # Errors
    ///
    /// [`ScopeError::NotNormal`] otherwise.
    pub fn new(text: &str) -> Result<Self, ScopeError> {
        if text == "." {
            return Ok(Self::all());
        }
        let trimmed = text.strip_suffix('/').unwrap_or(text);
        let normal = !trimmed.is_empty()
            && !trimmed.starts_with('/')
            && !trimmed.contains('\0')
            && trimmed
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".."));
        if normal {
            Ok(Self(trimmed.to_owned()))
        } else {
            Err(ScopeError::NotNormal(text.to_owned()))
        }
    }

    /// The path.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `path`, a repository-relative path Git reported, is this one or inside it.
    #[must_use]
    pub fn contains(&self, path: &str) -> bool {
        if self.0 == "." {
            return true;
        }
        path == self.0
            || path
                .strip_prefix(&self.0)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    /// Whether one of the two paths is equal to the other or inside it, by component.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.contains(&other.0) || other.contains(&self.0)
    }
}

impl fmt::Display for ScopePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The paths a writable assignment may change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope(BTreeSet<ScopePath>);

impl Scope {
    /// A scope of these paths.
    ///
    /// # Errors
    ///
    /// [`ScopeError::Empty`] for no path, [`ScopeError::NotNormal`] for the first path that is
    /// not normal.
    pub fn new<'a>(paths: impl IntoIterator<Item = &'a str>) -> Result<Self, ScopeError> {
        let paths = paths
            .into_iter()
            .map(ScopePath::new)
            .collect::<Result<BTreeSet<_>, _>>()?;
        if paths.is_empty() {
            return Err(ScopeError::Empty);
        }
        Ok(Self(paths))
    }

    /// Its paths, in order.
    pub fn paths(&self) -> impl Iterator<Item = &ScopePath> {
        self.0.iter()
    }

    /// Whether `path` is inside one of its paths.
    #[must_use]
    pub fn contains(&self, path: &str) -> bool {
        self.0.iter().any(|p| p.contains(path))
    }

    /// The first pair of paths, this scope's then the other's, that overlap.
    #[must_use]
    pub fn overlap<'s>(&'s self, other: &'s Self) -> Option<(&'s ScopePath, &'s ScopePath)> {
        self.0
            .iter()
            .flat_map(|mine| other.0.iter().map(move |theirs| (mine, theirs)))
            .find(|(mine, theirs)| mine.overlaps(theirs))
    }
}

/// What an assignment asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// An answer in words: no lease, no copy, no candidate.
    ReadOnly,
    /// Commits within a scope, handed back as a candidate.
    Writable(Scope),
}

/// An assignment as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// Its id.
    pub id: AssignmentId,
    /// The participant that created it.
    pub creator: ParticipantId,
    /// What it asks for.
    pub work: Work,
    /// The commit it starts from.
    pub base: CommitId,
    /// Where it is.
    pub state: State,
    /// Its assignee, once dispatched; kept after a reclaim until it is dispatched again.
    pub assignee: Option<ParticipantId>,
    /// Who dispatched it last.
    pub dispatcher: Option<ParticipantId>,
    /// Its latest candidate, by number, with its commit.
    pub latest: Option<(u32, CommitId)>,
}

/// Where a lease is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LeaseState {
    /// Taken by a dispatch whose copy is being prepared.
    Preparing,
    /// Held by a writer working on its assignment.
    Live,
    /// Given up by acceptance, abandonment, a failed preparation or the team's close. Final.
    Released,
    /// Taken back by a reclaim: its holder's reports are refused. Final.
    Superseded,
}

impl LeaseState {
    /// Every state.
    pub const ALL: [Self; 4] = [
        Self::Preparing,
        Self::Live,
        Self::Released,
        Self::Superseded,
    ];

    /// The state's stable name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Live => "live",
            Self::Released => "released",
            Self::Superseded => "superseded",
        }
    }

    /// The state a stored name gives.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Whether the lease holds its scope: preparing or live.
    #[must_use]
    pub fn holds(self) -> bool {
        match self {
            Self::Preparing | Self::Live => true,
            Self::Released | Self::Superseded => false,
        }
    }
}

/// A lease as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    /// Its id.
    pub id: LeaseId,
    /// The assignment it is for.
    pub assignment: AssignmentId,
    /// Its holder.
    pub holder: ParticipantId,
    /// What its holder may change.
    pub scope: Scope,
    /// The holder's isolation level when it was taken.
    pub level: Isolation,
    /// Where it is.
    pub state: LeaseState,
}

/// Why a decision is made: a reason, required to send back, abandon or override.
#[derive(Clone, PartialEq, Eq)]
pub struct Reason(Body);

impl Reason {
    /// The reason, if it says something.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        (!text.trim().is_empty()).then(|| Self(Body::new(text)))
    }

    /// Its text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reason({} bytes)", self.as_str().len())
    }
}

/// What a decision on a handed-back assignment is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Accept a candidate, by number; a read-only assignment's handback has none.
    Accept {
        /// The candidate the decider looked at.
        candidate: Option<u32>,
        /// A reason to accept despite what needs an override.
        override_reason: Option<Reason>,
    },
    /// Return it to its assignee, who continues on its branch.
    SendBack(Reason),
    /// End it.
    Abandon(Reason),
}

/// What needs an override to accept a candidate.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverrideCause {
    /// Paths outside the lease's scope that another writer holds or another open candidate
    /// changed.
    Contested(Vec<String>),
    /// The deciding role requires a passed verification of the candidate's commit, and there
    /// is none.
    Unverified,
}

impl fmt::Display for OverrideCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Contested(paths) => write!(f, "contested paths: {}", paths.join(", ")),
            Self::Unverified => {
                f.write_str("no passed verification of this commit, which your role requires")
            }
        }
    }
}

/// The facts an acceptance is judged on, read by the shell for the named candidate.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AcceptFacts {
    /// Its contested paths.
    pub contested: Vec<String>,
    /// Whether a run of its commit passed.
    pub passed: bool,
}

/// What a handback brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handback {
    /// A read-only assignment's answer.
    Text(Body),
    /// A writable assignment's candidate: the commit the copy's branch is at, and the paths Git
    /// says it changed from the base, each with whether it is outside the scope and contested.
    Candidate {
        /// The commit.
        commit: CommitId,
        /// Every changed path.
        paths: Vec<ChangedPath>,
    },
}

/// A path a candidate changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedPath {
    /// The path, as Git reported it.
    pub path: String,
    /// Outside the lease's scope.
    pub outside: bool,
    /// Outside, and held by another writer or changed by another open candidate.
    pub contested: bool,
}

/// How a verification run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The command exited 0.
    Passed,
    /// The command exited with another code.
    Failed,
    /// Killed at its timeout, ended by a signal, its log over the cap, or found running when
    /// the daemon started: nothing can be said of the commit.
    Untrustworthy,
    /// The base has no verification file, or one that does not parse.
    Undefined,
}

impl Outcome {
    /// The outcome's stable name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Untrustworthy => "untrustworthy",
            Self::Undefined => "undefined",
        }
    }
}

/// What a holder's state is, for a reclaim: decided from the store alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// A worker with neither a process nor a credential recorded: it has stopped and is not
    /// being started.
    StoppedWorker,
    /// A worker with a process or a credential recorded: running, or being started.
    RunningWorker,
    /// The Human's participant, which never stops.
    Human,
}

/// A transition of an assignment, as its event records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Created.
    Created,
    /// Dispatched to `to`; for a writable one, on its branch, within its scope, with the paths
    /// a preparation discarded from the copy.
    Dispatched {
        /// The assignee.
        to: ParticipantId,
        /// The branch its writer works on, for a writable one.
        branch: Option<String>,
        /// The paths a writable one may change; none for a read-only one.
        scope: Vec<String>,
        /// What was uncommitted in the copy and discarded.
        discarded: Vec<String>,
    },
    /// The assignee asked.
    Asked(Body),
    /// Someone answered.
    Answered(Body),
    /// Handed back.
    HandedBack {
        /// The candidate's number, for a writable one.
        candidate: Option<u32>,
        /// What it brought.
        handback: Handback,
    },
    /// A verification of a candidate was queued.
    VerificationQueued {
        /// The run.
        run: RunId,
        /// The commit it runs on.
        commit: CommitId,
    },
    /// A verification ended.
    Verified {
        /// The run.
        run: RunId,
        /// The commit it ran on.
        commit: CommitId,
        /// How it ended.
        outcome: Outcome,
    },
    /// Accepted.
    Accepted {
        /// The candidate, for a writable one.
        candidate: Option<u32>,
        /// What the override covered, with its reason, if one was given.
        overridden: Option<(Vec<OverrideCause>, Reason)>,
        /// Whether a passed verification covered the candidate's commit.
        verified: bool,
    },
    /// Sent back to its assignee.
    SentBack(Reason),
    /// Abandoned.
    Abandoned(Reason),
    /// A stopped holder's lease was superseded and the assignment returned to created.
    Reclaimed {
        /// The lease taken back, for a writable one.
        lease: Option<LeaseId>,
    },
    /// Descant released a preparing lease: its copy could not be prepared, or the daemon
    /// stopped before the dispatch finished. The assignment stays created.
    LeaseReleased {
        /// The lease.
        lease: LeaseId,
        /// Why, in words.
        cause: String,
    },
}

impl Event {
    /// The kind of the mail announcing it (CHG-001): a dispatch is a task, a send back rework,
    /// a handback a handback, a question an ask, anything else a note.
    #[must_use]
    pub fn notice_kind(&self) -> MailKind {
        match self {
            Self::Dispatched { .. } => MailKind::Task,
            Self::SentBack(_) => MailKind::Rework,
            Self::HandedBack { .. } => MailKind::Handback,
            Self::Asked(_) => MailKind::Ask,
            Self::Created
            | Self::Answered(_)
            | Self::VerificationQueued { .. }
            | Self::Verified { .. }
            | Self::Accepted { .. }
            | Self::Abandoned(_)
            | Self::Reclaimed { .. }
            | Self::LeaseReleased { .. } => MailKind::Note,
        }
    }

    /// The event's stable kind, as the store writes it.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Dispatched { .. } => "dispatched",
            Self::Asked(_) => "asked",
            Self::Answered(_) => "answered",
            Self::HandedBack { .. } => "handed_back",
            Self::VerificationQueued { .. } => "verification_queued",
            Self::Verified { .. } => "verified",
            Self::Accepted { .. } => "accepted",
            Self::SentBack(_) => "sent_back",
            Self::Abandoned(_) => "abandoned",
            Self::Reclaimed { .. } => "reclaimed",
            Self::LeaseReleased { .. } => "lease_released",
        }
    }

    /// The event's details as JSON text, for the store's record and the notice. Texts the
    /// participants wrote are included: the store keeps them as it keeps mail, and no log
    /// shows them (INV-006).
    #[must_use]
    pub fn details(&self) -> String {
        let mut o = json::Object::new();
        match self {
            Self::Created => {}
            Self::Dispatched {
                to,
                branch,
                scope,
                discarded,
            } => {
                o.number("to", to.get());
                if let Some(branch) = branch {
                    o.text("branch", branch);
                }
                if !scope.is_empty() {
                    o.texts("scope", scope);
                }
                if !discarded.is_empty() {
                    o.texts("discarded", discarded);
                }
            }
            Self::Asked(text) | Self::Answered(text) => o.text("text", text.as_str()),
            Self::HandedBack {
                candidate,
                handback,
            } => {
                if let Some(n) = candidate {
                    o.number("candidate", u64::from(*n));
                }
                match handback {
                    Handback::Text(text) => o.text("text", text.as_str()),
                    Handback::Candidate { commit, paths } => {
                        o.text("commit", commit.as_str());
                        let all: Vec<String> = paths.iter().map(|p| p.path.clone()).collect();
                        o.texts("paths", &all);
                        let outside: Vec<String> = paths
                            .iter()
                            .filter(|p| p.outside)
                            .map(|p| p.path.clone())
                            .collect();
                        let contested: Vec<String> = paths
                            .iter()
                            .filter(|p| p.contested)
                            .map(|p| p.path.clone())
                            .collect();
                        o.texts("outside", &outside);
                        o.texts("contested", &contested);
                    }
                }
            }
            Self::VerificationQueued { run, commit } => {
                o.number("run", run.get());
                o.text("commit", commit.as_str());
            }
            Self::Verified {
                run,
                commit,
                outcome,
            } => {
                o.number("run", run.get());
                o.text("commit", commit.as_str());
                o.text("result", outcome.name());
            }
            Self::Accepted {
                candidate,
                overridden,
                verified,
            } => {
                if let Some(n) = candidate {
                    o.number("candidate", u64::from(*n));
                }
                o.boolean("verified", *verified);
                if let Some((causes, reason)) = overridden {
                    let covered: Vec<String> = causes
                        .iter()
                        .map(|c| match c {
                            OverrideCause::Contested(_) => "contested".to_owned(),
                            OverrideCause::Unverified => "unverified".to_owned(),
                        })
                        .collect();
                    o.texts("override_covers", &covered);
                    o.text("override_reason", reason.as_str());
                }
            }
            Self::SentBack(reason) | Self::Abandoned(reason) => {
                o.text("reason", reason.as_str());
            }
            Self::Reclaimed { lease } => {
                if let Some(lease) = lease {
                    o.number("superseded_lease", lease.get());
                }
            }
            Self::LeaseReleased { lease, cause } => {
                o.number("lease", lease.get());
                o.text("cause", cause);
            }
        }
        o.finish()
    }

    /// The notice of this event, as the mail text its recipients receive: a sentence, then the
    /// event as JSON.
    #[must_use]
    pub fn notice(
        &self,
        assignment: AssignmentId,
        event: EventId,
        actor: Option<ParticipantId>,
    ) -> Body {
        let a = assignment.get();
        let sentence = match self {
            Self::Created => format!("Assignment {a} was created."),
            Self::Dispatched {
                branch: Some(branch),
                scope,
                ..
            } => format!(
                "Assignment {a} is dispatched to you: work on branch `{branch}` in your copy, \
                 changing only {}, commit, and hand it back. What it asks your tool \
                 `assignments` gives, naming it. Run Git from your copy's directory, as plain \
                 `git add` and `git commit`, without `git -C` or `cd … &&`, each as a command \
                 of its own, not joined to another with `&&` or `;`: only those are allowed \
                 without asking.",
                scope
                    .iter()
                    .map(|p| format!("`{p}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Dispatched { branch: None, .. } => {
                format!(
                    "Assignment {a} is dispatched to you: answer it with hand_back. What it \
                     asks your tool `assignments` gives, naming it."
                )
            }
            Self::Asked(_) => format!("A question on assignment {a}."),
            Self::Answered(_) => format!("An answer on assignment {a}."),
            Self::HandedBack { .. } => format!("Assignment {a} was handed back, to be decided."),
            Self::VerificationQueued { .. } => {
                format!("A verification of assignment {a} is queued.")
            }
            // Sent from the requester to itself (D-014): the text says whose result it is.
            Self::Verified {
                run,
                commit,
                outcome,
            } => {
                format!(
                    "Descant's verification run {} of assignment {a}, on commit {commit}, \
                     ended: {}.",
                    run.get(),
                    outcome.name()
                )
            }
            Self::Accepted { .. } => format!("Assignment {a} was accepted."),
            Self::SentBack(_) => format!(
                "Assignment {a} was sent back to you: continue on its branch and hand it back."
            ),
            Self::Abandoned(_) => format!("Assignment {a} was abandoned."),
            Self::Reclaimed { .. } => {
                format!("Assignment {a} was reclaimed from its stopped holder.")
            }
            Self::LeaseReleased { .. } => {
                format!("Assignment {a} could not be dispatched; it is created again.")
            }
        };
        let mut o = json::Object::new();
        o.number("assignment", a);
        o.number("event", event.get());
        o.text("kind", self.kind());
        if let Some(actor) = actor {
            o.number("by", actor.get());
        }
        o.raw("details", &self.details());
        Body::new(format!("{sentence}\n{}", o.finish()))
    }
}

/// What happens to the assignment's lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseChange {
    /// Nothing: there is none, or it stays as it is.
    Keep,
    /// It is released.
    Release,
    /// It is superseded.
    Supersede,
}

/// What an allowed act does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    /// The assignment's next state.
    pub next: State,
    /// The event to record.
    pub event: Event,
    /// Who gets a notice of it: one each, folded.
    pub notices: BTreeSet<ParticipantId>,
    /// What happens to its lease.
    pub lease: LeaseChange,
    /// The kind of the earlier event this one answers, whose notice to the actor its notices
    /// name in `reply_to`: an answer the question, a decision the handback (CHG-001).
    pub replies_to: Option<&'static str>,
}

/// The act a refusal is about, in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Act {
    /// Create an assignment.
    Create,
    /// Dispatch one.
    Dispatch,
    /// Ask about one.
    Ask,
    /// Answer a question on one.
    Answer,
    /// Hand one back.
    HandBack,
    /// Verify a candidate.
    Verify,
    /// Decide on a handed-back one.
    Decide,
    /// Abandon one.
    Abandon,
    /// Reclaim one.
    Reclaim,
    /// List the team's assignments, or one with its history: no transition.
    List,
}

impl Act {
    /// The act in words.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::Create => "create an assignment",
            Self::Dispatch => "dispatch an assignment",
            Self::Ask => "ask about this assignment",
            Self::Answer => "answer on an assignment",
            Self::HandBack => "hand this assignment back",
            Self::Verify => "verify a candidate",
            Self::Decide => "decide on an assignment",
            Self::Abandon => "abandon this assignment",
            Self::Reclaim => "reclaim an assignment",
            Self::List => "list assignments",
        }
    }
}

/// Why `writer_limit` refuses a lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterLimit {
    /// A writer at level `none` excludes every other: this one holds a lease, or the new one is
    /// at `none` and another holds one.
    LevelNone {
        /// The holder of the lease in the way.
        holder: ParticipantId,
    },
    /// The team's preparing and live leases number its `max_writers`.
    Max(u32),
}

/// Why a work act is refused. Each has a stable code ([`WorkRefusal::CODES`]); the words are for
/// people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkRefusal {
    /// The team has work rules and the directory it is founded in is in no Git repository.
    NotARepository,
    /// The team has no work rules, or the caller's role lacks the right, or the caller is not
    /// the assignee, or the assignee's role may not write.
    WorkNotAllowed {
        /// What was refused.
        act: Act,
        /// Why, in words.
        why: String,
    },
    /// No assignment of the team has this number.
    UnknownAssignment(u64),
    /// The act is not allowed in the assignment's state.
    WrongState {
        /// What was refused.
        act: Act,
        /// The assignment's state.
        state: State,
    },
    /// The assignee already holds a preparing or live lease.
    WriterBusy {
        /// The assignee.
        holder: ParticipantId,
        /// The assignment of its lease.
        assignment: AssignmentId,
    },
    /// A preparing or live lease's scope overlaps the new one.
    ScopeConflict {
        /// The new scope's path.
        path: ScopePath,
        /// The other scope's path.
        other_path: ScopePath,
        /// The other lease's assignment.
        other: AssignmentId,
    },
    /// No more writers now.
    WriterLimit(WriterLimit),
    /// The copy could not be prepared.
    CopyUnusable(String),
    /// The copy's Git settings are not those Descant gave it.
    CopyTampered(String),
    /// The copy has uncommitted changes, up to ten of them named.
    CopyDirty(Vec<String>),
    /// The copy is not on the assignment's branch.
    WrongBranch {
        /// The branch it must be on.
        expected: String,
    },
    /// The commit the call named is not the copy's `HEAD`.
    NotHead {
        /// The copy's `HEAD`.
        head: CommitId,
    },
    /// The commit does not descend from the recorded base.
    NotDescendant {
        /// The recorded base.
        base: CommitId,
    },
    /// The commit is the base or the previous candidate.
    NoChange(CommitId),
    /// The candidate named is not the assignment's latest.
    NotLatest {
        /// The latest, if there is one.
        latest: Option<u32>,
    },
    /// Accepting needs an override, with a reason, for these.
    OverrideNeeded(Vec<OverrideCause>),
    /// The holder is running, or being started: reclaim proves a stop and never guesses one.
    HolderRunning(ParticipantId),
    /// The caller's lease on this assignment was superseded by a reclaim.
    LeaseSuperseded(LeaseId),
}

impl WorkRefusal {
    /// Every code, in the order of the design's contract table: the closed list clients match.
    pub const CODES: [&'static str; 18] = [
        "not_a_repository",
        "work_not_allowed",
        "unknown_assignment",
        "wrong_state",
        "writer_busy",
        "scope_conflict",
        "writer_limit",
        "copy_unusable",
        "copy_tampered",
        "copy_dirty",
        "wrong_branch",
        "not_head",
        "not_descendant",
        "no_change",
        "not_latest",
        "override_needed",
        "holder_running",
        "lease_superseded",
    ];

    /// The refusal's stable code.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotARepository => "not_a_repository",
            Self::WorkNotAllowed { .. } => "work_not_allowed",
            Self::UnknownAssignment(_) => "unknown_assignment",
            Self::WrongState { .. } => "wrong_state",
            Self::WriterBusy { .. } => "writer_busy",
            Self::ScopeConflict { .. } => "scope_conflict",
            Self::WriterLimit(_) => "writer_limit",
            Self::CopyUnusable(_) => "copy_unusable",
            Self::CopyTampered(_) => "copy_tampered",
            Self::CopyDirty(_) => "copy_dirty",
            Self::WrongBranch { .. } => "wrong_branch",
            Self::NotHead { .. } => "not_head",
            Self::NotDescendant { .. } => "not_descendant",
            Self::NoChange(_) => "no_change",
            Self::NotLatest { .. } => "not_latest",
            Self::OverrideNeeded(_) => "override_needed",
            Self::HolderRunning(_) => "holder_running",
            Self::LeaseSuperseded(_) => "lease_superseded",
        }
    }
}

impl fmt::Display for WorkRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotARepository => f.write_str(
                "this score has work rules, and the directory is in no Git repository; found \
                 the team from inside one",
            ),
            Self::WorkNotAllowed { act, why } => {
                write!(f, "you may not {}: {why}", act.words())
            }
            Self::UnknownAssignment(n) => write!(f, "the team has no assignment {n}"),
            Self::WrongState { act, state } => {
                write!(f, "cannot {} while it is {state}", act.words())
            }
            Self::WriterBusy { holder, assignment } => write!(
                f,
                "participant {} already holds a lease, for assignment {}; it takes one writable \
                 assignment at a time",
                holder.get(),
                assignment.get()
            ),
            Self::ScopeConflict {
                path,
                other_path,
                other,
            } => write!(
                f,
                "scope path `{path}` overlaps `{other_path}`, which assignment {} holds",
                other.get()
            ),
            Self::WriterLimit(WriterLimit::LevelNone { holder }) => write!(
                f,
                "a writer at isolation `none` excludes every other, and participant {} holds a \
                 lease",
                holder.get()
            ),
            Self::WriterLimit(WriterLimit::Max(max)) => write!(
                f,
                "the team has {max} writers already, as many as its score's `max_writers` allows"
            ),
            Self::CopyUnusable(why) => write!(f, "the writer's copy could not be prepared: {why}"),
            Self::CopyTampered(why) => write!(
                f,
                "the copy's Git settings are not those Descant gave it, so Descant runs no Git \
                 there: {why}"
            ),
            Self::CopyDirty(paths) => write!(
                f,
                "the copy has uncommitted changes; commit them or remove them: {}",
                paths.join(", ")
            ),
            Self::WrongBranch { expected } => {
                write!(
                    f,
                    "the copy is not on branch `{expected}`; check it out and hand back"
                )
            }
            Self::NotHead { head } => {
                write!(
                    f,
                    "the commit named is not the copy's HEAD, which is {head}"
                )
            }
            Self::NotDescendant { base } => write!(
                f,
                "the commit does not descend from the assignment's base {base}; do not rebase \
                 the branch onto another commit"
            ),
            Self::NoChange(commit) => write!(
                f,
                "{commit} is the base or the previous candidate: commit your work first"
            ),
            Self::NotLatest { latest: Some(n) } => {
                write!(f, "the candidate named is not the latest, which is {n}")
            }
            Self::NotLatest { latest: None } => f.write_str("the assignment has no candidate"),
            Self::OverrideNeeded(causes) => {
                let causes: Vec<String> = causes.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "accepting needs an override with a reason, for {}",
                    causes.join("; ")
                )
            }
            Self::HolderRunning(holder) => write!(
                f,
                "participant {} is running or being started; stop it first: a reclaim needs a \
                 proven stop",
                holder.get()
            ),
            Self::LeaseSuperseded(lease) => write!(
                f,
                "your lease {} on this assignment was superseded by a reclaim; it is no longer \
                 yours",
                lease.get()
            ),
        }
    }
}

/// The acting participant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    /// Its id.
    pub id: ParticipantId,
    /// Its role.
    pub role: RoleName,
}

impl From<&Member> for Actor {
    fn from(member: &Member) -> Self {
        Self {
            id: member.id,
            role: member.role.clone(),
        }
    }
}

/// The team the acts happen in: its score and its live participants.
#[derive(Debug, Clone, Copy)]
pub struct Team<'t> {
    /// Its score.
    pub score: &'t Score,
    /// Its participants that take part now.
    pub members: &'t [Member],
}

impl Team<'_> {
    fn require(&self, actor: &Actor, right: Right, act: Act) -> Result<(), WorkRefusal> {
        if !self.score.has_work_rules() {
            return Err(WorkRefusal::WorkNotAllowed {
                act,
                why: "the team's score has no work rules".into(),
            });
        }
        if self.score.may(&actor.role, right) {
            Ok(())
        } else {
            Err(WorkRefusal::WorkNotAllowed {
                act,
                why: format!("role `{}` does not have the right `{right}`", actor.role),
            })
        }
    }

    /// The participants whose role has `right`.
    fn with(&self, right: Right) -> impl Iterator<Item = ParticipantId> + '_ {
        self.members
            .iter()
            .filter(move |m| self.score.may(&m.role, right))
            .map(|m| m.id)
    }
}

fn state_is(a: &Assignment, act: Act, allowed: &[State]) -> Result<(), WorkRefusal> {
    if allowed.contains(&a.state) {
        Ok(())
    } else {
        Err(WorkRefusal::WrongState {
            act,
            state: a.state,
        })
    }
}

fn not_assignee(act: Act) -> WorkRefusal {
    WorkRefusal::WorkNotAllowed {
        act,
        why: "you are not its assignee".into(),
    }
}

/// Folds recipients: each once, the actor never.
fn recipients(
    actor: &Actor,
    who: impl IntoIterator<Item = ParticipantId>,
) -> BTreeSet<ParticipantId> {
    who.into_iter().filter(|p| *p != actor.id).collect()
}

/// Whether `actor`'s role has `right` in a team with work rules, for the shell to decide before
/// it reads the assignment an act names, so that a participant without the right learns nothing
/// of the team's assignments.
///
/// # Errors
///
/// `work_not_allowed` for `act` without the right or work rules.
pub fn may(team: Team<'_>, actor: &Actor, right: Right, act: Act) -> Result<(), WorkRefusal> {
    team.require(actor, right, act)
}

/// The acts a participant of `role` may make on assignments under `score`, which its tools
/// list (FEAT-004 design, "Tools and commands"): those its rights give, and, for a role with any
/// right, the acts of a possible assignee (`ask` and `hand_back`) and listing. A role without
/// rights, as every role of a conversation-only score, has none, and takes no assignment.
#[must_use]
pub fn acts(score: &Score, role: &RoleName) -> BTreeSet<Act> {
    let Some(rights) = score.role(role).map(|r| &r.work) else {
        return BTreeSet::new();
    };
    if rights.is_empty() {
        return BTreeSet::new();
    }
    let has = |right| rights.contains(&right);
    let mut acts = BTreeSet::from([Act::Ask, Act::HandBack, Act::List]);
    for (act, given) in [
        (Act::Create, has(Right::Create)),
        (Act::Dispatch, has(Right::Dispatch)),
        (Act::Answer, has(Right::Answer)),
        (Act::Verify, has(Right::Verify)),
        (Act::Decide, has(Right::Decide)),
        (Act::Abandon, has(Right::Create) || has(Right::Decide)),
        (Act::Reclaim, has(Right::Dispatch)),
    ] {
        if given {
            acts.insert(act);
        }
    }
    acts
}

/// Whether `actor`'s role may make `act` at all ([`acts`]), for the shell to decide before it
/// reads the assignment an act names, so that a participant that may not learns nothing of the
/// team's assignments. The act itself is then decided by its own function.
///
/// # Errors
///
/// `work_not_allowed` in a conversation-only team, or for a role whose rights do not give `act`.
pub fn may_act(team: Team<'_>, actor: &Actor, act: Act) -> Result<(), WorkRefusal> {
    if !team.score.has_work_rules() {
        return Err(WorkRefusal::WorkNotAllowed {
            act,
            why: "the team's score has no work rules".into(),
        });
    }
    if acts(team.score, &actor.role).contains(&act) {
        return Ok(());
    }
    let role = &actor.role;
    let why = match act {
        Act::Create => format!("role `{role}` does not have the right `create`"),
        Act::Dispatch | Act::Reclaim => format!("role `{role}` does not have the right `dispatch`"),
        Act::Answer => format!("role `{role}` does not have the right `answer`"),
        Act::Verify => format!("role `{role}` does not have the right `verify`"),
        Act::Decide => format!("role `{role}` does not have the right `decide`"),
        Act::Abandon => format!("role `{role}` has neither the right `create` nor `decide`"),
        Act::Ask | Act::HandBack | Act::List => {
            format!("role `{role}` has no work right, and takes no assignment")
        }
    };
    Err(WorkRefusal::WorkNotAllowed { act, why })
}

/// Decides a listing of the team's assignments, or of one with its history: any participant
/// of a team with work rules may read them.
///
/// # Errors
///
/// `work_not_allowed` in a conversation-only team.
pub fn list(team: Team<'_>, actor: &Actor) -> Result<(), WorkRefusal> {
    let _ = actor;
    if team.score.has_work_rules() {
        Ok(())
    } else {
        Err(WorkRefusal::WorkNotAllowed {
            act: Act::List,
            why: "the team's score has no work rules".into(),
        })
    }
}

/// Decides a creation. The shell checks the base resolves in the team's repository.
///
/// # Errors
///
/// `work_not_allowed` without the `create` right or work rules.
pub fn create(team: Team<'_>, actor: &Actor) -> Result<Transition, WorkRefusal> {
    team.require(actor, Right::Create, Act::Create)?;
    Ok(Transition {
        next: State::Created,
        event: Event::Created,
        notices: BTreeSet::new(),
        lease: LeaseChange::Keep,
        replies_to: None,
    })
}

/// Decides a dispatch of `a` to `to`. A writable one then needs [`take_lease`], and its event
/// names the branch and what the preparation discarded, which the shell fills in.
///
/// # Errors
///
/// `work_not_allowed` without the `dispatch` right, when the assignee's role has no work right
/// (it lists no work tool, so it could not hand back), or when a writable one goes to a
/// participant whose role may not write; `wrong_state` unless created.
pub fn dispatch(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    to: &Member,
) -> Result<Transition, WorkRefusal> {
    team.require(actor, Right::Dispatch, Act::Dispatch)?;
    state_is(a, Act::Dispatch, &[State::Created])?;
    if acts(team.score, &to.role).is_empty() {
        return Err(WorkRefusal::WorkNotAllowed {
            act: Act::Dispatch,
            why: format!(
                "participant {}'s role `{}` has no work right, and takes no assignment",
                to.id.get(),
                to.role
            ),
        });
    }
    if let Work::Writable(_) = a.work
        && (to.kind == ParticipantKind::Human || !team.score.may(&to.role, Right::Write))
    {
        return Err(WorkRefusal::WorkNotAllowed {
            act: Act::Dispatch,
            why: format!(
                "the assignment is writable, and participant {}'s role `{}` may not write",
                to.id.get(),
                to.role
            ),
        });
    }
    Ok(Transition {
        next: State::Dispatched,
        event: Event::Dispatched {
            to: to.id,
            branch: None,
            scope: match &a.work {
                Work::ReadOnly => Vec::new(),
                Work::Writable(scope) => scope.paths().map(ToString::to_string).collect(),
            },
            discarded: Vec::new(),
        },
        notices: recipients(actor, [to.id]),
        lease: LeaseChange::Keep,
        replies_to: None,
    })
}

/// Decides a question by the assignee.
///
/// # Errors
///
/// `work_not_allowed` for anyone but the assignee; `wrong_state` unless dispatched.
pub fn ask(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    text: Body,
) -> Result<Transition, WorkRefusal> {
    if !team.score.has_work_rules() || a.assignee != Some(actor.id) {
        return Err(not_assignee(Act::Ask));
    }
    state_is(a, Act::Ask, &[State::Dispatched])?;
    Ok(Transition {
        next: a.state,
        event: Event::Asked(text),
        notices: recipients(
            actor,
            a.dispatcher.into_iter().chain(team.with(Right::Answer)),
        ),
        lease: LeaseChange::Keep,
        replies_to: None,
    })
}

/// Decides an answer.
///
/// # Errors
///
/// `work_not_allowed` without the `answer` right; `wrong_state` unless dispatched.
pub fn answer(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    text: Body,
) -> Result<Transition, WorkRefusal> {
    team.require(actor, Right::Answer, Act::Answer)?;
    state_is(a, Act::Answer, &[State::Dispatched])?;
    Ok(Transition {
        next: a.state,
        event: Event::Answered(text),
        notices: recipients(actor, a.assignee),
        lease: LeaseChange::Keep,
        replies_to: Some("asked"),
    })
}

/// Whether `actor` may hand `a` back at all, before the shell looks at a writable one's copy:
/// what [`hand_back`] checks first, with its refusals, but `no_change`.
///
/// # Errors
///
/// `lease_superseded`, `work_not_allowed` or `wrong_state`, as [`hand_back`].
pub fn may_hand_back(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    lease: Option<&Lease>,
) -> Result<(), WorkRefusal> {
    if let Some(lease) = lease
        && lease.holder == actor.id
        && lease.state == LeaseState::Superseded
    {
        return Err(WorkRefusal::LeaseSuperseded(lease.id));
    }
    if !team.score.has_work_rules() || a.assignee != Some(actor.id) {
        return Err(not_assignee(Act::HandBack));
    }
    state_is(a, Act::HandBack, &[State::Dispatched])?;
    if let Work::Writable(_) = a.work {
        let live = lease.is_some_and(|l| l.holder == actor.id && l.state == LeaseState::Live);
        if !live {
            return Err(WorkRefusal::WorkNotAllowed {
                act: Act::HandBack,
                why: "you hold no live lease on it".into(),
            });
        }
    }
    Ok(())
}

/// Decides a handback. `lease` is the caller's latest lease on this assignment, if it has one;
/// the shell has run the copy's checks and numbered nothing yet.
///
/// # Errors
///
/// `lease_superseded` when the caller's lease was taken back; `work_not_allowed` for anyone but
/// the assignee, or a handback of the wrong kind; `wrong_state` unless dispatched; `no_change`
/// for a commit equal to the base or the latest candidate.
pub fn hand_back(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    lease: Option<&Lease>,
    handback: Handback,
) -> Result<Transition, WorkRefusal> {
    may_hand_back(team, actor, a, lease)?;
    let candidate = match (&a.work, &handback) {
        (Work::ReadOnly, Handback::Text(_)) => None,
        (Work::Writable(_), Handback::Candidate { commit, .. }) => {
            let previous = a.latest.as_ref().map(|(_, c)| c);
            if *commit == a.base || previous == Some(commit) {
                return Err(WorkRefusal::NoChange(commit.clone()));
            }
            Some(a.latest.as_ref().map_or(1, |(n, _)| n + 1))
        }
        (Work::ReadOnly, Handback::Candidate { .. }) => {
            return Err(WorkRefusal::WorkNotAllowed {
                act: Act::HandBack,
                why: "the assignment is read-only: hand back a text, not a commit".into(),
            });
        }
        (Work::Writable(_), Handback::Text(_)) => {
            return Err(WorkRefusal::WorkNotAllowed {
                act: Act::HandBack,
                why: "the assignment is writable: hand back a commit".into(),
            });
        }
    };
    Ok(Transition {
        next: State::HandedBack,
        event: Event::HandedBack {
            candidate,
            handback,
        },
        notices: recipients(
            actor,
            a.dispatcher.into_iter().chain(team.with(Right::Decide)),
        ),
        lease: LeaseChange::Keep,
        replies_to: None,
    })
}

/// Decides a request to verify the latest candidate; the shell queues `run` on its commit.
///
/// # Errors
///
/// `work_not_allowed` without the `verify` right; `wrong_state` unless handed back with a
/// candidate.
pub fn verify(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    run: RunId,
) -> Result<Transition, WorkRefusal> {
    team.require(actor, Right::Verify, Act::Verify)?;
    state_is(a, Act::Verify, &[State::HandedBack])?;
    let Some((_, commit)) = &a.latest else {
        return Err(WorkRefusal::WorkNotAllowed {
            act: Act::Verify,
            why: "the assignment is read-only and has no candidate".into(),
        });
    };
    Ok(Transition {
        next: a.state,
        event: Event::VerificationQueued {
            run,
            commit: commit.clone(),
        },
        notices: BTreeSet::new(),
        lease: LeaseChange::Keep,
        replies_to: None,
    })
}

/// The event and notice of a run's end: to whoever requested it, itself included (D-014).
#[must_use]
pub fn verified(
    a: &Assignment,
    requester: ParticipantId,
    run: RunId,
    commit: CommitId,
    outcome: Outcome,
) -> Transition {
    Transition {
        next: a.state,
        event: Event::Verified {
            run,
            commit,
            outcome,
        },
        notices: BTreeSet::from([requester]),
        lease: LeaseChange::Keep,
        replies_to: None,
    }
}

/// Decides on a handed-back assignment. `facts` are read for the named candidate.
///
/// # Errors
///
/// `work_not_allowed` without the `decide` right; `wrong_state` unless handed back;
/// `not_latest` for a candidate that is not the latest; `override_needed` for contested paths,
/// or a missing passed verification the role requires, without an override's reason.
pub fn decide(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    decision: Decision,
    facts: &AcceptFacts,
) -> Result<Transition, WorkRefusal> {
    team.require(actor, Right::Decide, Act::Decide)?;
    state_is(a, Act::Decide, &[State::HandedBack])?;
    let notices = recipients(actor, a.assignee.into_iter().chain(a.dispatcher));
    let (next, event, lease) = match decision {
        Decision::Accept {
            candidate,
            override_reason,
        } => {
            let latest = a.latest.as_ref().map(|(n, _)| *n);
            if candidate != latest {
                return Err(WorkRefusal::NotLatest { latest });
            }
            let mut causes = Vec::new();
            if !facts.contested.is_empty() {
                causes.push(OverrideCause::Contested(facts.contested.clone()));
            }
            let requires = team
                .score
                .role(&actor.role)
                .is_some_and(|r| r.require_verification);
            if requires && latest.is_some() && !facts.passed {
                causes.push(OverrideCause::Unverified);
            }
            let overridden = match (causes.is_empty(), override_reason) {
                // An override where nothing needs one overrides nothing, and is not recorded.
                (true, _) => None,
                (false, None) => return Err(WorkRefusal::OverrideNeeded(causes)),
                (false, Some(reason)) => Some((causes, reason)),
            };
            let event = Event::Accepted {
                candidate,
                overridden,
                verified: facts.passed,
            };
            (State::Accepted, event, LeaseChange::Release)
        }
        Decision::SendBack(reason) => (
            State::Dispatched,
            Event::SentBack(reason),
            LeaseChange::Keep,
        ),
        Decision::Abandon(reason) => (
            State::Abandoned,
            Event::Abandoned(reason),
            LeaseChange::Release,
        ),
    };
    Ok(Transition {
        next,
        event,
        notices,
        lease,
        replies_to: Some("handed_back"),
    })
}

/// Decides an abandonment outside a decision: of a created or dispatched assignment, by its
/// creator with the `create` right or by a role with `decide`.
///
/// # Errors
///
/// `work_not_allowed` for anyone else; `wrong_state` for a handed-back one (decide abandons it)
/// or a final one.
pub fn abandon(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    reason: Reason,
) -> Result<Transition, WorkRefusal> {
    let creator = a.creator == actor.id && team.require(actor, Right::Create, Act::Abandon).is_ok();
    if !creator {
        team.require(actor, Right::Decide, Act::Abandon)
            .map_err(|_| WorkRefusal::WorkNotAllowed {
                act: Act::Abandon,
                why: "only its creator, or a role with the right `decide`, abandons it".into(),
            })?;
    }
    state_is(a, Act::Abandon, &[State::Created, State::Dispatched])?;
    Ok(Transition {
        next: State::Abandoned,
        event: Event::Abandoned(reason),
        notices: recipients(actor, a.assignee.into_iter().chain(a.dispatcher)),
        lease: LeaseChange::Release,
        replies_to: None,
    })
}

/// Decides a reclaim of a dispatched assignment whose assignee is `holder`; `lease` is the
/// assignment's live lease, if it is writable.
///
/// # Errors
///
/// `work_not_allowed` without the `dispatch` right; `wrong_state` unless dispatched;
/// `holder_running` unless the assignee is a worker proven stopped.
pub fn reclaim(
    team: Team<'_>,
    actor: &Actor,
    a: &Assignment,
    holder: Holder,
    lease: Option<LeaseId>,
) -> Result<Transition, WorkRefusal> {
    team.require(actor, Right::Dispatch, Act::Reclaim)?;
    state_is(a, Act::Reclaim, &[State::Dispatched])?;
    let assignee = a.assignee.ok_or(WorkRefusal::WrongState {
        act: Act::Reclaim,
        state: a.state,
    })?;
    match holder {
        Holder::StoppedWorker => {}
        Holder::RunningWorker | Holder::Human => return Err(WorkRefusal::HolderRunning(assignee)),
    }
    Ok(Transition {
        next: State::Created,
        event: Event::Reclaimed { lease },
        notices: recipients(actor, [assignee].into_iter().chain(a.dispatcher)),
        lease: LeaseChange::Supersede,
        replies_to: None,
    })
}

/// Decides whether `holder`, at `level`, may take a lease on `scope` among the team's `leases`
/// (all of them; only those preparing or live count), under the score's `max_writers`.
///
/// # Errors
///
/// `writer_busy`, `scope_conflict`, then `writer_limit`, in the design's order.
pub fn take_lease(
    leases: &[Lease],
    holder: ParticipantId,
    scope: &Scope,
    level: Isolation,
    max_writers: u32,
) -> Result<(), WorkRefusal> {
    let holding: Vec<&Lease> = leases.iter().filter(|l| l.state.holds()).collect();
    if let Some(busy) = holding.iter().find(|l| l.holder == holder) {
        return Err(WorkRefusal::WriterBusy {
            holder,
            assignment: busy.assignment,
        });
    }
    for other in &holding {
        if let Some((mine, theirs)) = scope.overlap(&other.scope) {
            return Err(WorkRefusal::ScopeConflict {
                path: mine.clone(),
                other_path: theirs.clone(),
                other: other.assignment,
            });
        }
    }
    if let Some(other) = holding
        .iter()
        .find(|l| l.level == Isolation::None || level == Isolation::None)
    {
        return Err(WorkRefusal::WriterLimit(WriterLimit::LevelNone {
            holder: other.holder,
        }));
    }
    if holding.len() >= usize::try_from(max_writers).unwrap_or(usize::MAX) {
        return Err(WorkRefusal::WriterLimit(WriterLimit::Max(max_writers)));
    }
    Ok(())
}

/// Marks each path a candidate changed: outside `scope`, and contested when also inside the
/// scope of another lease that holds (`others`) or among `open_paths`, the paths of other
/// assignments' open candidates.
#[must_use]
pub fn changed_paths(
    paths: &[String],
    scope: &Scope,
    others: &[&Scope],
    open_paths: &BTreeSet<String>,
) -> Vec<ChangedPath> {
    paths
        .iter()
        .map(|path| {
            let outside = !scope.contains(path);
            let contested =
                outside && (others.iter().any(|s| s.contains(path)) || open_paths.contains(path));
            ChangedPath {
                path: path.clone(),
                outside,
                contested,
            }
        })
        .collect()
}

/// The event of a preparing lease Descant releases, with no notice: the dispatch never reached
/// its assignee.
#[must_use]
pub fn lease_released(a: &Assignment, lease: LeaseId, cause: String) -> Transition {
    Transition {
        next: a.state,
        event: Event::LeaseReleased { lease, cause },
        notices: BTreeSet::new(),
        lease: LeaseChange::Release,
        replies_to: None,
    }
}

/// The reason every open assignment of a closed team is abandoned with.
pub const TEAM_CLOSED: &str = "team closed";

/// The event of an open assignment abandoned as its team closes (FEAT-004 design, "Closing a
/// team with work"), Descant acting: from any state that is not final, with no notice, since
/// the team is closed, and its lease released.
#[must_use]
pub fn closed_with_team() -> Transition {
    Transition {
        next: State::Abandoned,
        event: Event::Abandoned(Reason(Body::new(TEAM_CLOSED))),
        notices: BTreeSet::new(),
        lease: LeaseChange::Release,
        replies_to: None,
    }
}

/// The branch a writer works on for an assignment.
#[must_use]
pub fn branch(team: &str, assignment: AssignmentId) -> String {
    format!("descant/{team}/{}", assignment.get())
}

/// The client identifier of a notice: one per event and recipient (D-014).
#[must_use]
pub fn notice_client_id(event: EventId, recipient: ParticipantId) -> String {
    format!("notice:{}:{}", event.get(), recipient.get())
}

/// JSON text without a dependency: `domain` stays free of external crates.
mod json {
    use std::fmt::Write as _;

    /// A JSON object written field by field.
    pub(super) struct Object(String);

    impl Object {
        pub(super) fn new() -> Self {
            Self(String::from("{"))
        }

        fn key(&mut self, key: &str) {
            if self.0.len() > 1 {
                self.0.push(',');
            }
            string(&mut self.0, key);
            self.0.push(':');
        }

        pub(super) fn number(&mut self, key: &str, value: u64) {
            self.key(key);
            let _ = write!(self.0, "{value}");
        }

        pub(super) fn boolean(&mut self, key: &str, value: bool) {
            self.key(key);
            self.0.push_str(if value { "true" } else { "false" });
        }

        pub(super) fn text(&mut self, key: &str, value: &str) {
            self.key(key);
            string(&mut self.0, value);
        }

        pub(super) fn texts(&mut self, key: &str, values: &[String]) {
            self.key(key);
            self.0.push('[');
            for (n, value) in values.iter().enumerate() {
                if n > 0 {
                    self.0.push(',');
                }
                string(&mut self.0, value);
            }
            self.0.push(']');
        }

        /// A value that is already JSON text.
        pub(super) fn raw(&mut self, key: &str, json: &str) {
            self.key(key);
            self.0.push_str(json);
        }

        pub(super) fn finish(mut self) -> String {
            self.0.push('}');
            self.0
        }
    }

    /// Writes `text` as a JSON string.
    fn string(out: &mut String, text: &str) {
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if u32::from(c) < 0x20 => {
                    let _ = write!(out, "\\u{:04x}", u32::from(c));
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }
}
