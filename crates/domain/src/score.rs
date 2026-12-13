//! A team's shape: its roles, who may message and start whom, their work rights, and its limits
//! (FEAT-002 design, "Scores"; FEAT-004 design, "Work rules in a score"). A [`Score`] exists only once [`Score::new`] has found no [`Problem`], so every
//! role a score names is defined and every role can come to exist in a team.
//!
//! The file format and where each problem is in the file belong to the `score` crate; the
//! rules here say what a score means.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// A role's name: lowercase ASCII letters, digits and `-`, starting with a letter, so that it
/// can never be read as a participant id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RoleName(String);

impl RoleName {
    /// The name, if it has the allowed form.
    #[must_use]
    pub fn new(name: &str) -> Option<Self> {
        let mut chars = name.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase());
        let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        (first_ok && rest_ok).then(|| Self(name.to_owned()))
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RoleName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a worker in a role may do without asking: in Phase 1, edit files and run commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Permissions {
    /// The agent's own permission prompts are answered no.
    #[default]
    Refuse,
    /// The agent's own permission prompts are answered yes.
    Allow,
}

/// What separates a worker from the rest of the machine. Neither level contains anything: a
/// worker at either can write anywhere its user can.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Isolation {
    /// Nothing: the worker runs as the user; a writer at this level excludes every other.
    #[default]
    None,
    /// A writer works in a copy of its own, beside other writers within their scopes.
    Worktree,
}

impl Isolation {
    /// Every level, in the order a score's checker lists them.
    pub const ALL: [Self; 2] = [Self::None, Self::Worktree];

    /// The level's name, as a score writes it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Worktree => "worktree",
        }
    }

    /// The level a score's name gives.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.name() == name)
    }

    /// What the level does not prevent, in the words `start`, `status` and `descant view` use
    /// (REQ-028; FEAT-004 design, "Security"; AC-010, AC-014): neither level contains
    /// anything.
    #[must_use]
    pub fn does_not_prevent(self) -> &'static str {
        match self {
            Self::None => {
                "isolation `none` prevents nothing: the worker can read and write anywhere you \
                 can, as you"
            }
            Self::Worktree => {
                "isolation `worktree` contains nothing: the writer works in a copy of its own \
                 but can write anywhere you can, the team's repository and other copies \
                 included; a lease and a scope prevent collisions between cooperating writers, \
                 and the checks at handback detect what a writer changed in its own copy, not \
                 elsewhere"
            }
        }
    }
}

/// What a role may do with assignments (FEAT-004 design, "Work rules in a score").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Right {
    /// Create an assignment, and abandon one it created that is not handed back.
    Create,
    /// Dispatch an assignment to a participant, and reclaim a stopped holder's lease.
    Dispatch,
    /// Answer a question on an assignment.
    Answer,
    /// Accept, send back or abandon a handed-back assignment, and abandon a dispatched one.
    Decide,
    /// Have Descant run the verification of a candidate.
    Verify,
    /// Receive a writable dispatch: hold a lease, ask, and hand back.
    Write,
}

impl Right {
    /// Every right, in the order a score's checker lists them.
    pub const ALL: [Self; 6] = [
        Self::Create,
        Self::Dispatch,
        Self::Answer,
        Self::Decide,
        Self::Verify,
        Self::Write,
    ];

    /// The right's name, as a score writes it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Dispatch => "dispatch",
            Self::Answer => "answer",
            Self::Decide => "decide",
            Self::Verify => "verify",
            Self::Write => "write",
        }
    }

    /// The right a score's name gives.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|right| right.name() == name)
    }
}

impl fmt::Display for Right {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The live leases a team with work rules allows when its score names no limit.
pub const DEFAULT_MAX_WRITERS: u32 = 3;

/// A role as a score declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    /// The roles its participants may send mail to.
    pub may_message: BTreeSet<RoleName>,
    /// The roles its participants may start.
    pub may_start: BTreeSet<RoleName>,
    /// How many participants may hold it at once.
    pub max_instances: u32,
    /// What its workers may do without asking.
    pub permissions: Permissions,
    /// What separates its workers from the machine.
    pub isolation: Isolation,
    /// What its participants may do with assignments; empty in a conversation-only role.
    pub work: BTreeSet<Right>,
    /// Whether its acceptances need a passed verification of the accepted commit, or an
    /// override.
    pub require_verification: bool,
}

impl Default for Role {
    fn default() -> Self {
        Self {
            may_message: BTreeSet::new(),
            may_start: BTreeSet::new(),
            max_instances: 1,
            permissions: Permissions::default(),
            isolation: Isolation::default(),
            work: BTreeSet::new(),
            require_verification: false,
        }
    }
}

/// A score's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most participants the team may have, the Human included.
    pub max_participants: u32,
    /// The most live leases the team may have, when the score names it.
    pub max_writers: Option<u32>,
}

/// Which list of a role names another role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Route {
    /// `may_message`.
    Message,
    /// `may_start`.
    Start,
}

/// What a score must not be.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Problem {
    /// It defines no role.
    NoRoles,
    /// The founder takes a role it does not define.
    UndefinedFounder(RoleName),
    /// A role's route names a role it does not define.
    UndefinedRole {
        /// The role whose list it is.
        role: RoleName,
        /// Which list.
        route: Route,
        /// The name that is not a role.
        name: RoleName,
    },
    /// No participant could ever hold the role: it is not the founder's, and no chain of starts
    /// from the founder reaches it.
    Unreachable(RoleName),
    /// A chain of starts reaches the role, but the shortest needs more places than the team
    /// allows.
    BeyondLimit {
        /// The role.
        role: RoleName,
        /// The places the shortest chain needs, the founder's included.
        places: u32,
    },
    /// A role allows no instance.
    NoInstances(RoleName),
    /// The team allows no participant.
    NoParticipants,
    /// `require_verification` on a role that may not decide.
    VerificationWithoutDecide(RoleName),
    /// An isolation level other than `none` on a role that may not write.
    IsolationWithoutWrite(RoleName),
    /// `max_writers` in a score without work rules.
    WritersWithoutWork,
    /// A writer limit of zero in a score with writers.
    NoWriterPlaces,
    /// A score with work rules in which no role has this right.
    MissingRight(Right),
    /// The founder's role, which the Human holds, may write; the Human holds no lease.
    FounderWrites(RoleName),
}

/// A team's shape, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Score {
    founder: RoleName,
    max_participants: u32,
    max_writers: u32,
    roles: BTreeMap<RoleName, Role>,
}

impl Score {
    /// Checks a score and returns it, or every problem it has, in a stable order.
    ///
    /// # Errors
    ///
    /// Every [`Problem`] found.
    pub fn new(
        founder: RoleName,
        limits: Limits,
        roles: BTreeMap<RoleName, Role>,
    ) -> Result<Self, Vec<Problem>> {
        let Limits {
            max_participants,
            max_writers,
        } = limits;
        let mut problems = BTreeSet::new();
        work_problems(&founder, max_writers, &roles, &mut problems);
        if roles.is_empty() {
            problems.insert(Problem::NoRoles);
        } else if !roles.contains_key(&founder) {
            problems.insert(Problem::UndefinedFounder(founder.clone()));
        }
        if max_participants == 0 {
            problems.insert(Problem::NoParticipants);
        }
        for (role, declared) in &roles {
            if declared.max_instances == 0 {
                problems.insert(Problem::NoInstances(role.clone()));
            }
            for (route, names) in [
                (Route::Message, &declared.may_message),
                (Route::Start, &declared.may_start),
            ] {
                for name in names.iter().filter(|name| !roles.contains_key(*name)) {
                    problems.insert(Problem::UndefinedRole {
                        role: role.clone(),
                        route,
                        name: name.clone(),
                    });
                }
            }
        }
        // Routes and the limit are judged apart, each as if the other were right, so that
        // fixing one problem never reveals another that was there all along. A role with no
        // instance has that problem already and is not reported again.
        if roles.contains_key(&founder) {
            let reached = distances(&founder, &roles);
            for (role, declared) in &roles {
                if declared.max_instances == 0 || *role == founder {
                    continue;
                }
                match reached.get(role) {
                    None => {
                        problems.insert(Problem::Unreachable(role.clone()));
                    }
                    Some(starts) if max_participants > 0 && starts + 1 > max_participants => {
                        problems.insert(Problem::BeyondLimit {
                            role: role.clone(),
                            places: starts + 1,
                        });
                    }
                    Some(_) => {}
                }
            }
        }
        if problems.is_empty() {
            Ok(Self {
                founder,
                max_participants,
                max_writers: max_writers.unwrap_or(DEFAULT_MAX_WRITERS),
                roles,
            })
        } else {
            Err(problems.into_iter().collect())
        }
    }

    /// The role the founding participant takes.
    #[must_use]
    pub fn founder(&self) -> &RoleName {
        &self.founder
    }

    /// The most participants the team may have, the Human included.
    #[must_use]
    pub fn max_participants(&self) -> u32 {
        self.max_participants
    }

    /// The most live leases the team may have.
    #[must_use]
    pub fn max_writers(&self) -> u32 {
        self.max_writers
    }

    /// Whether any role has a work right: a score without is conversation-only, and its team
    /// needs no repository and shows no work concept.
    #[must_use]
    pub fn has_work_rules(&self) -> bool {
        self.roles.values().any(|role| !role.work.is_empty())
    }

    /// Whether a participant in `role` has `right`.
    #[must_use]
    pub fn may(&self, role: &RoleName, right: Right) -> bool {
        self.role(role).is_some_and(|r| r.work.contains(&right))
    }

    /// The roles that have `right`.
    pub fn roles_with(&self, right: Right) -> impl Iterator<Item = &RoleName> {
        self.roles
            .iter()
            .filter(move |(_, role)| role.work.contains(&right))
            .map(|(name, _)| name)
    }

    /// The pairs of roles between which work notices travel but `may_message` does not let
    /// mail travel: notices follow the work rights, and the score's checker notes each pair.
    #[must_use]
    pub fn notice_routes_outside_messages(&self) -> BTreeSet<(RoleName, RoleName)> {
        let with = |right| self.roles_with(right).cloned().collect::<BTreeSet<_>>();
        let writers = with(Right::Write);
        let mut coordinators = with(Right::Dispatch);
        coordinators.extend(with(Right::Answer));
        coordinators.extend(with(Right::Decide));
        let mut routes = BTreeSet::new();
        for writer in &writers {
            for coordinator in &coordinators {
                routes.insert((writer.clone(), coordinator.clone()));
                routes.insert((coordinator.clone(), writer.clone()));
            }
        }
        for decider in with(Right::Decide) {
            for dispatcher in with(Right::Dispatch) {
                routes.insert((decider.clone(), dispatcher));
            }
        }
        routes
            .into_iter()
            .filter(|(from, to)| from != to && !self.may_message(from, to))
            .collect()
    }

    /// Every role, by name.
    #[must_use]
    pub fn roles(&self) -> &BTreeMap<RoleName, Role> {
        &self.roles
    }

    /// A role, if the score defines it.
    #[must_use]
    pub fn role(&self, name: &RoleName) -> Option<&Role> {
        self.roles.get(name)
    }

    /// Whether a participant in `from` may send mail to one in `to`.
    #[must_use]
    pub fn may_message(&self, from: &RoleName, to: &RoleName) -> bool {
        self.role(from)
            .is_some_and(|role| role.may_message.contains(to))
    }

    /// Whether a participant in `from` may start a worker in `role`.
    #[must_use]
    pub fn may_start(&self, from: &RoleName, role: &RoleName) -> bool {
        self.role(from).is_some_and(|r| r.may_start.contains(role))
    }
}

/// The problems of a score's work rules.
fn work_problems(
    founder: &RoleName,
    max_writers: Option<u32>,
    roles: &BTreeMap<RoleName, Role>,
    problems: &mut BTreeSet<Problem>,
) {
    let has_work = roles.values().any(|role| !role.work.is_empty());
    for (name, role) in roles {
        if role.require_verification && !role.work.contains(&Right::Decide) {
            problems.insert(Problem::VerificationWithoutDecide(name.clone()));
        }
        if role.isolation != Isolation::None && !role.work.contains(&Right::Write) {
            problems.insert(Problem::IsolationWithoutWrite(name.clone()));
        }
        if name == founder && role.work.contains(&Right::Write) {
            problems.insert(Problem::FounderWrites(name.clone()));
        }
    }
    if !has_work {
        if max_writers.is_some() {
            problems.insert(Problem::WritersWithoutWork);
        }
        return;
    }
    if max_writers == Some(0) {
        problems.insert(Problem::NoWriterPlaces);
    }
    for right in [
        Right::Create,
        Right::Dispatch,
        Right::Answer,
        Right::Decide,
        Right::Write,
    ] {
        if !roles.values().any(|role| role.work.contains(&right)) {
            problems.insert(Problem::MissingRight(right));
        }
    }
}

/// Every role a chain of starts reaches from the founder, with the fewest starts it takes.
/// The founder's role counts as held, whatever its own count says (that is a problem of its
/// own); any other role that allows no instance never exists, so it starts no one. A role `d`
/// starts away needs a participant in each role on the way, so `d + 1` places.
#[must_use]
pub fn distances(founder: &RoleName, roles: &BTreeMap<RoleName, Role>) -> BTreeMap<RoleName, u32> {
    let mut seen = BTreeMap::new();
    if !roles.contains_key(founder) {
        return seen;
    }
    seen.insert(founder.clone(), 0);
    let exists = |role: &RoleName| roles.get(role).is_some_and(|r| r.max_instances > 0);
    // Breadth first, so each role is reached first at its fewest starts.
    let mut frontier = vec![founder.clone()];
    let mut starts = 0;
    while !frontier.is_empty() {
        starts += 1;
        let mut next = Vec::new();
        for role in &frontier {
            for started in roles.get(role).into_iter().flat_map(|r| &r.may_start) {
                if exists(started) && !seen.contains_key(started) {
                    seen.insert(started.clone(), starts);
                    next.push(started.clone());
                }
            }
        }
        frontier = next;
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> RoleName {
        RoleName::new(text).unwrap()
    }

    fn limits(max_participants: u32) -> Limits {
        Limits {
            max_participants,
            max_writers: None,
        }
    }

    fn worker(message: &[&str], start: &[&str], work: &[Right]) -> Role {
        Role {
            work: work.iter().copied().collect(),
            ..role(message, start)
        }
    }

    #[test]
    fn every_right_and_level_has_one_name() {
        for right in Right::ALL {
            assert_eq!(Right::named(right.name()), Some(right));
        }
        for level in Isolation::ALL {
            assert_eq!(Isolation::named(level.name()), Some(level));
        }
        assert_eq!(Right::named("merge"), None);
        assert_eq!(Isolation::named("sandbox"), None);
    }

    #[test]
    fn a_conversation_only_score_has_no_work_rules() {
        let roles = BTreeMap::from([(name("a"), role(&[], &[]))]);
        let score = Score::new(name("a"), limits(8), roles.clone()).unwrap();
        assert!(!score.has_work_rules());
        assert_eq!(score.max_writers(), DEFAULT_MAX_WRITERS);
        let with_writers = Limits {
            max_writers: Some(2),
            ..limits(8)
        };
        assert_eq!(
            Score::new(name("a"), with_writers, roles).unwrap_err(),
            [Problem::WritersWithoutWork]
        );
    }

    #[test]
    fn work_rules_are_judged_as_a_whole() {
        let lead = worker(&["peer"], &["peer"], &[Right::Create, Right::Dispatch]);
        let peer = Role {
            isolation: Isolation::Worktree,
            ..worker(&["lead"], &[], &[Right::Write])
        };
        let watcher = Role {
            require_verification: true,
            isolation: Isolation::Worktree,
            ..worker(&[], &[], &[Right::Verify])
        };
        let roles = BTreeMap::from([
            (name("lead"), lead),
            (name("peer"), peer),
            (name("watcher"), watcher),
        ]);
        let mut lead_starts = roles.clone();
        lead_starts
            .get_mut(&name("lead"))
            .unwrap()
            .may_start
            .insert(name("watcher"));
        let none_writers = Limits {
            max_writers: Some(0),
            ..limits(8)
        };
        assert_eq!(
            Score::new(name("lead"), none_writers, lead_starts).unwrap_err(),
            [
                Problem::VerificationWithoutDecide(name("watcher")),
                Problem::IsolationWithoutWrite(name("watcher")),
                Problem::NoWriterPlaces,
                Problem::MissingRight(Right::Answer),
                Problem::MissingRight(Right::Decide),
            ]
        );
    }

    #[test]
    fn the_founder_holds_no_lease() {
        let roles = BTreeMap::from([(
            name("lead"),
            worker(
                &[],
                &[],
                &[
                    Right::Create,
                    Right::Dispatch,
                    Right::Answer,
                    Right::Decide,
                    Right::Write,
                ],
            ),
        )]);
        assert_eq!(
            Score::new(name("lead"), limits(8), roles).unwrap_err(),
            [Problem::FounderWrites(name("lead"))]
        );
    }

    #[test]
    fn notices_may_travel_where_mail_may_not() {
        let all = [Right::Create, Right::Dispatch, Right::Answer, Right::Decide];
        let roles = BTreeMap::from([
            (name("lead"), worker(&["peer"], &["peer"], &all)),
            (name("peer"), worker(&[], &[], &[Right::Write])),
        ]);
        let score = Score::new(name("lead"), limits(8), roles).unwrap();
        assert!(score.has_work_rules());
        assert!(score.may(&name("peer"), Right::Write));
        assert!(!score.may(&name("peer"), Right::Decide));
        assert_eq!(
            score.notice_routes_outside_messages(),
            BTreeSet::from([(name("peer"), name("lead"))])
        );
    }

    fn role(message: &[&str], start: &[&str]) -> Role {
        Role {
            may_message: message.iter().map(|n| name(n)).collect(),
            may_start: start.iter().map(|n| name(n)).collect(),
            ..Role::default()
        }
    }

    #[test]
    fn role_names_cannot_look_like_ids() {
        assert!(RoleName::new("peer-2").is_some());
        for bad in ["", "2", "Peer", "peer_2", "-peer", "pe er"] {
            assert!(RoleName::new(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let roles = BTreeMap::from([
            (name("lead"), role(&["ghost"], &["peer"])),
            (name("peer"), role(&["lead"], &[])),
            (
                name("lonely"),
                Role {
                    max_instances: 0,
                    ..role(&[], &[])
                },
            ),
        ]);
        let problems = Score::new(name("lead"), limits(8), roles.clone()).unwrap_err();
        assert_eq!(
            problems,
            [
                Problem::UndefinedRole {
                    role: name("lead"),
                    route: Route::Message,
                    name: name("ghost")
                },
                // Not also unreachable: a role with no instance has one problem.
                Problem::NoInstances(name("lonely")),
            ]
        );
        // With no place at all, no role is called beyond the limit on top.
        let problems = Score::new(name("lead"), limits(0), roles).unwrap_err();
        assert!(problems.contains(&Problem::NoParticipants), "{problems:?}");
        assert!(
            !problems
                .iter()
                .any(|p| matches!(p, Problem::BeyondLimit { .. })),
            "{problems:?}"
        );
    }

    #[test]
    fn a_role_is_reachable_through_a_chain_of_starts() {
        let roles = BTreeMap::from([
            (name("a"), role(&[], &["b"])),
            (name("b"), role(&[], &["c"])),
            (name("c"), role(&["a"], &[])),
        ]);
        let score = Score::new(name("a"), limits(8), roles).unwrap();
        assert!(score.may_start(&name("b"), &name("c")));
        assert!(score.may_message(&name("c"), &name("a")));
        assert!(!score.may_message(&name("a"), &name("c")));
    }

    #[test]
    fn a_role_further_than_the_participant_limit_is_beyond_it() {
        let roles = || {
            BTreeMap::from([
                (name("a"), role(&[], &["b"])),
                (name("b"), role(&[], &["c"])),
                (name("c"), role(&[], &[])),
            ])
        };
        assert!(Score::new(name("a"), limits(3), roles()).is_ok());
        let beyond = |role: &str, places| Problem::BeyondLimit {
            role: name(role),
            places,
        };
        assert_eq!(
            Score::new(name("a"), limits(2), roles()).unwrap_err(),
            [beyond("c", 3)]
        );
        assert_eq!(
            Score::new(name("a"), limits(1), roles()).unwrap_err(),
            [beyond("b", 2), beyond("c", 3)]
        );
    }

    #[test]
    fn a_role_with_no_instance_starts_no_one() {
        let roles = BTreeMap::from([
            (name("lead"), role(&[], &["peer"])),
            (
                name("peer"),
                Role {
                    max_instances: 0,
                    ..role(&[], &["other"])
                },
            ),
            (name("other"), role(&[], &[])),
        ]);
        assert_eq!(
            Score::new(name("lead"), limits(8), roles).unwrap_err(),
            [
                Problem::Unreachable(name("other")),
                Problem::NoInstances(name("peer"))
            ]
        );
    }

    #[test]
    fn a_founder_role_with_no_instance_is_the_one_problem() {
        let roles = BTreeMap::from([
            (
                name("lead"),
                Role {
                    max_instances: 0,
                    ..role(&[], &["peer"])
                },
            ),
            (name("peer"), role(&[], &[])),
        ]);
        assert_eq!(
            Score::new(name("lead"), limits(8), roles).unwrap_err(),
            [Problem::NoInstances(name("lead"))]
        );
    }

    #[test]
    fn an_undefined_founder_is_one_problem() {
        let roles = BTreeMap::from([(name("a"), role(&[], &[]))]);
        assert_eq!(
            Score::new(name("z"), limits(8), roles).unwrap_err(),
            [Problem::UndefinedFounder(name("z"))]
        );
    }
}
