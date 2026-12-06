//! The Human's `config.toml` ([`descant_agents::config`]), read again at each worker start so a
//! change to it takes effect without restarting the daemon.

use descant_agents::config::{self, Config};

/// The configuration, or the default when there is no file.
///
/// # Errors
///
/// The file's findings, or why it could not be read, in words for the caller.
pub(crate) fn load() -> Result<Config, String> {
    let Some(path) = descant_protocol::config_file() else {
        return Ok(Config::default());
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    config::parse(&text).map_err(|findings| {
        let listed: Vec<String> = findings.iter().map(ToString::to_string).collect();
        format!("{} has findings: {}", path.display(), listed.join("; "))
    })
}
