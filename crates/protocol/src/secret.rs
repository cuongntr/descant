//! Values that must never reach a log line: they have no `Display`, and their `Debug` shows
//! no content (FEAT-002 design, "Security"; proposed invariant 6).

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A participant's credential: 32 random bytes, written as 64 lowercase hex digits.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Credential(String);

impl Credential {
    /// Wraps the text of a credential file, without its surrounding whitespace.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.trim().to_owned())
    }

    /// The text, to hash or to write to its file.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credential(..)")
    }
}

/// A mail's text on the wire.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct MailText(String);

impl MailText {
    /// Wraps a mail's text.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for MailText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MailText({} bytes)", self.0.len())
    }
}
