//! Pure rules of Descant: ids, scores, mail lifecycle, turn settlement, refusals. No I/O, no
//! async, no clock.
//!
//! Every new state must be decided everywhere it is matched, so a catch-all `_` arm over an
//! enum is refused here (FEAT-002 design, "The turn proof").
#![deny(clippy::wildcard_enum_match_arm)]

pub mod assignment;
pub mod authorize;
pub mod batch;
pub mod card;
pub mod ids;
pub mod mail;
pub mod score;
pub mod team;
pub mod turn;
pub mod waiting;
