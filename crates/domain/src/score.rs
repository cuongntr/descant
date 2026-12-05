//! A team's shape: its roles, who may message and start whom, and its limits (FEAT-002 design,
//! "Scores"). A [`Score`] exists only once [`Score::new`] has found no [`Problem`], so every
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

/// What separates a worker from the rest of the machine. Phase 1 has only `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Isolation {
    /// Nothing: the worker runs as the user, in the user's directory.
    #[default]
    None,
}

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
}

impl Default for Role {
    fn default() -> Self {
        Self {
            may_message: BTreeSet::new(),
            may_start: BTreeSet::new(),
            max_instances: 1,
            permissions: Permissions::default(),
            isolation: Isolation::default(),
        }
    }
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
    /// No participant could ever hold the role: it is not the founder's, and no role that
    /// can come to exist may start it within the team's participant limit.
    Unreachable(RoleName),
    /// A role allows no instance.
    NoInstances(RoleName),
    /// The team allows no participant.
    NoParticipants,
}

/// A team's shape, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Score {
    founder: RoleName,
    max_participants: u32,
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
        max_participants: u32,
        roles: BTreeMap<RoleName, Role>,
    ) -> Result<Self, Vec<Problem>> {
        let mut problems = BTreeSet::new();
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
        // With no place at all, or a founder's role that allows no instance, that is the one
        // problem; every other role being unreachable follows from it and says nothing more.
        let founder_exists = roles.get(&founder).is_some_and(|r| r.max_instances > 0);
        if founder_exists && max_participants > 0 {
            let reachable = distances(&founder, &roles, max_participants);
            // A role with no instance has that problem already; it is not reported twice.
            let unreachable = roles
                .iter()
                .filter(|(role, r)| r.max_instances > 0 && !reachable.contains_key(*role));
            for (role, _) in unreachable {
                problems.insert(Problem::Unreachable(role.clone()));
            }
        }
        if problems.is_empty() {
            Ok(Self {
                founder,
                max_participants,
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

/// The roles that can come to exist in a team of at most `max_participants`, each with the
/// fewest starts it takes from the founder. A role `d` starts away needs a participant in each
/// role on the way, so `d + 1` places; a role that allows no instance never exists, so it
/// starts no one.
#[must_use]
pub fn distances(
    founder: &RoleName,
    roles: &BTreeMap<RoleName, Role>,
    max_participants: u32,
) -> BTreeMap<RoleName, u32> {
    let mut seen = BTreeMap::new();
    let exists = |role: &RoleName| roles.get(role).is_some_and(|r| r.max_instances > 0);
    if max_participants == 0 || !exists(founder) {
        return seen;
    }
    seen.insert(founder.clone(), 0);
    // Breadth first, so each role is reached first at its fewest starts.
    let mut frontier = vec![founder.clone()];
    let mut starts = 0;
    while !frontier.is_empty() && starts + 1 < max_participants {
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
        let problems = Score::new(name("lead"), 8, roles.clone()).unwrap_err();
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
        // With no place at all, no role is called unreachable on top.
        let problems = Score::new(name("lead"), 0, roles).unwrap_err();
        assert!(problems.contains(&Problem::NoParticipants), "{problems:?}");
        assert!(
            !problems
                .iter()
                .any(|p| matches!(p, Problem::Unreachable(_))),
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
        let score = Score::new(name("a"), 8, roles).unwrap();
        assert!(score.may_start(&name("b"), &name("c")));
        assert!(score.may_message(&name("c"), &name("a")));
        assert!(!score.may_message(&name("a"), &name("c")));
    }

    #[test]
    fn a_role_further_than_the_participant_limit_is_unreachable() {
        let roles = || {
            BTreeMap::from([
                (name("a"), role(&[], &["b"])),
                (name("b"), role(&[], &["c"])),
                (name("c"), role(&[], &[])),
            ])
        };
        assert!(Score::new(name("a"), 3, roles()).is_ok());
        assert_eq!(
            Score::new(name("a"), 2, roles()).unwrap_err(),
            [Problem::Unreachable(name("c"))]
        );
        assert_eq!(
            Score::new(name("a"), 1, roles()).unwrap_err(),
            [
                Problem::Unreachable(name("b")),
                Problem::Unreachable(name("c"))
            ]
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
            Score::new(name("lead"), 8, roles).unwrap_err(),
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
            Score::new(name("lead"), 8, roles).unwrap_err(),
            [Problem::NoInstances(name("lead"))]
        );
    }

    #[test]
    fn an_undefined_founder_is_one_problem() {
        let roles = BTreeMap::from([(name("a"), role(&[], &[]))]);
        assert_eq!(
            Score::new(name("z"), 8, roles).unwrap_err(),
            [Problem::UndefinedFounder(name("z"))]
        );
    }
}
