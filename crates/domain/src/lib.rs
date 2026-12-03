//! Pure rules of Descant: ids, scores, mail lifecycle, turn settlement, refusals. No I/O, no async, no clock.
//!
//! Every new state must be decided everywhere it is matched, so a catch-all `_` arm over an
//! enum is refused here (design, "The turn proof").
#![deny(clippy::wildcard_enum_match_arm)]
