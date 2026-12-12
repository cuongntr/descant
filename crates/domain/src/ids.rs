//! Identifiers. Each is its own type, so a mail id can never be passed where a turn id is meant.

/// Declares a numeric id newtype. The store assigns the numbers; `domain` only compares them.
macro_rules! numeric_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            /// Wraps a number the store assigned.
            #[must_use]
            pub const fn new(value: u64) -> Self {
                Self(value)
            }

            /// The number, for storing.
            #[must_use]
            pub const fn get(self) -> u64 {
                self.0
            }
        }
    };
}

numeric_id!(
    /// A team, unique across the store.
    TeamId
);
numeric_id!(
    /// A mail, unique across the store.
    MailId
);
numeric_id!(
    /// A turn Descant opened for a worker, or for the Human's participant while a session
    /// attends it; unique across the store.
    TurnId
);
numeric_id!(
    /// An attended session: a coding-agent session of the Human's that Descant's hooks, server
    /// or extension registered (FEAT-003). Unique across the store.
    SessionId
);
numeric_id!(
    /// A participant of one team: the Human or a worker.
    ParticipantId
);
numeric_id!(
    /// An assignment of one team (FEAT-004), unique across the store.
    AssignmentId
);
numeric_id!(
    /// A lease: one participant's right to write a scope for one assignment, unique across the
    /// store.
    LeaseId
);
numeric_id!(
    /// A recorded transition of an assignment, unique across the store.
    EventId
);
numeric_id!(
    /// A verification run, unique across the store.
    RunId
);

/// The identifier a coding agent itself gives a turn, such as Codex's `turn.id`. Claude Code
/// and pi give none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentTurnId(String);

impl AgentTurnId {
    /// Wraps the agent's own identifier.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The identifier as the agent wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The identifier a sender gives a mail so that sending it again does not record it twice.
/// Unique per sender.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClientId(String);

impl ClientId {
    /// Wraps the sender's identifier.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The identifier as the sender wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a participant is. A worker has turns; the Human's participant has them only while a
/// session attends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipantKind {
    /// The person who founded the team.
    Human,
    /// A coding agent Descant started for a role.
    Worker,
}
