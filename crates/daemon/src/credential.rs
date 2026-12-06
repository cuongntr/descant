//! Credentials: 32 random bytes, kept in clear only in a 0600 file and in the store as a
//! SHA-256 hash (FEAT-002 design, "Credentials"). Only the hash is compared.

use std::fmt::Write as _;
use std::path::Path;

use descant_protocol::Credential;
use descant_store::Store;
use sha2::{Digest, Sha256};

use crate::DaemonError;
use crate::state;

/// The hash a credential is stored and compared as.
pub(crate) fn hash(credential: &Credential) -> [u8; 32] {
    Sha256::digest(credential.expose().as_bytes()).into()
}

/// Whether `credential` is the one whose hash is `expected`, in time that does not depend on
/// where they differ.
pub(crate) fn matches(credential: &Credential, expected: &[u8; 32]) -> bool {
    let presented = hash(credential);
    presented
        .iter()
        .zip(expected)
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

/// A new credential from the operating system's random source.
pub(crate) fn generate() -> Result<Credential, DaemonError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| DaemonError::Io {
        doing: "drawing a random credential".into(),
        source: std::io::Error::other(e),
    })?;
    let mut text = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    Ok(Credential::new(&text))
}

/// The hash of the Human's credential. The file at `path` holds the credential: written the
/// first time, read every later time. The store holds its hash, which follows the file, so a
/// Human who replaces the file replaces the credential.
pub(crate) fn human(path: &Path, store: &mut Store) -> Result<[u8; 32], DaemonError> {
    let credential = match std::fs::read_to_string(path) {
        Ok(text) if !text.trim().is_empty() => Credential::new(&text),
        Ok(_) => fresh(path)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fresh(path)?,
        Err(e) => return Err(DaemonError::io(format!("reading {}", path.display()))(e)),
    };
    let hashed = hash(&credential);
    if store.human_credential_hash()? != Some(hashed) {
        store.set_human_credential_hash(&hashed)?;
    }
    Ok(hashed)
}

fn fresh(path: &Path) -> Result<Credential, DaemonError> {
    let credential = generate()?;
    state::write_private(path, &format!("{}\n", credential.expose()))?;
    Ok(credential)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_credential_matches() {
        let one = generate().unwrap();
        let other = generate().unwrap();
        assert_eq!(one.expose().len(), 64);
        assert!(matches(&one, &hash(&one)));
        assert!(!matches(&other, &hash(&one)));
    }
}
