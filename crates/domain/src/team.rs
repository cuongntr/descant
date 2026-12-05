//! Naming a team (FEAT-002 design, "Control methods"): the name the Human asks for, or the
//! score's name with `-2`, `-3`... when that is taken.

use std::fmt;

use crate::score::RoleName;

/// The longest team name, in bytes.
pub const MAX_NAME: usize = 64;

/// Why a team cannot have the name asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameFault {
    /// The name breaks the rule of a name.
    Malformed(String),
    /// The score's name, which the team would be named after, breaks the rule.
    ScoreNameMalformed(String),
    /// A team has this name already.
    Taken(String),
    /// Every free name made from the score's name is too long.
    TooLong(String),
}

impl fmt::Display for NameFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rule = "use lowercase letters, digits and `-`, starting with a letter, at most 64";
        match self {
            Self::Malformed(name) => write!(f, "`{name}` is not a team name: {rule}"),
            Self::ScoreNameMalformed(score) => write!(
                f,
                "`{score}` is not a team name: {rule}; give the team a name"
            ),
            Self::Taken(name) => write!(f, "a team named `{name}` exists already"),
            Self::TooLong(score) => write!(
                f,
                "a team named after score `{score}` would be too long; give the team a name"
            ),
        }
    }
}

/// Whether `name` may name a team: the rule of a role name, and at most [`MAX_NAME`] bytes.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME && RoleName::new(name).is_some()
}

/// The name of a team founded from the score named `score`: `requested` if given, else the
/// score's name, with the first free suffix when it is `taken`.
///
/// # Errors
///
/// The [`NameFault`] that applies.
pub fn name_team(
    score: &str,
    requested: Option<&str>,
    taken: &[String],
) -> Result<String, NameFault> {
    let is_taken = |name: &str| taken.iter().any(|t| t == name);
    if let Some(name) = requested {
        return if !valid_name(name) {
            Err(NameFault::Malformed(name.to_owned()))
        } else if is_taken(name) {
            Err(NameFault::Taken(name.to_owned()))
        } else {
            Ok(name.to_owned())
        };
    }
    if !valid_name(score) {
        return Err(NameFault::ScoreNameMalformed(score.to_owned()));
    }
    // `taken` is finite, so a free suffix comes.
    let mut free = score.to_owned();
    let mut n = 1;
    while is_taken(&free) {
        n += 1;
        free = format!("{score}-{n}");
    }
    if valid_name(&free) {
        Ok(free)
    } else {
        Err(NameFault::TooLong(score.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(names: &[&str]) -> Vec<String> {
        names.iter().map(|&n| n.to_owned()).collect()
    }

    #[test]
    fn a_team_is_named_after_its_score_with_the_first_free_suffix() {
        assert_eq!(name_team("slp", None, &[]), Ok("slp".into()));
        assert_eq!(name_team("slp", None, &taken(&["slp"])), Ok("slp-2".into()));
        assert_eq!(
            name_team("slp", None, &taken(&["slp", "slp-2"])),
            Ok("slp-3".into())
        );
    }

    #[test]
    fn a_requested_name_must_be_well_formed_and_free() {
        assert_eq!(name_team("slp", Some("mine"), &[]), Ok("mine".into()));
        assert_eq!(
            name_team("slp", Some("Mine"), &[]),
            Err(NameFault::Malformed("Mine".into()))
        );
        assert_eq!(
            name_team("slp", Some("mine"), &taken(&["mine"])),
            Err(NameFault::Taken("mine".into()))
        );
    }

    #[test]
    fn a_name_past_the_limit_is_refused() {
        let long = format!("a{}", "b".repeat(MAX_NAME - 1));
        assert_eq!(name_team(&long, None, &[]), Ok(long.clone()));
        assert_eq!(
            name_team(&long, None, std::slice::from_ref(&long)),
            Err(NameFault::TooLong(long.clone()))
        );
        assert_eq!(
            name_team("My Score", None, &[]),
            Err(NameFault::ScoreNameMalformed("My Score".into()))
        );
    }
}
