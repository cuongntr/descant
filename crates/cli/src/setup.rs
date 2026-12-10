//! `descant setup`: sets up, or with `--remove` takes out, the Human's own coding agents:
//! Claude Code, Codex and pi.

use descant_attended::setup::{self, ClaudeCodeHome, CodexHome, PiHome, Run, Setup};
use descant_protocol::StateDir;

/// `descant setup`'s arguments.
#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    /// Make the changes, instead of only listing them.
    #[arg(long)]
    yes: bool,
    /// Take out what setup added, and list what the agent changed itself since.
    #[arg(long)]
    remove: bool,
    /// Refuse, instead of waiting, while another setup or removal runs.
    #[arg(long)]
    no_wait: bool,
}

/// Runs setup or its removal for this state directory, writing what it does to stdout.
pub(crate) fn setup(state: &StateDir, args: &Args) -> Result<(), String> {
    let root = std::path::absolute(state.root())
        .map_err(|e| format!("the state directory {}: {e}", state.root().display()))?;
    let descant =
        std::env::current_exe().map_err(|e| format!("finding the descant binary: {e}"))?;
    let claude_code = ClaudeCodeHome::from(
        std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from),
        std::env::home_dir(),
        std::env::var_os("PATH").as_deref(),
    );
    let claude_running = descant_daemon::processes_running("claude").unwrap_or_default();
    let codex = CodexHome::from(
        std::env::var_os("CODEX_HOME")
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from),
        std::env::home_dir(),
        std::env::var_os("PATH").as_deref(),
    );
    let codex_running = descant_daemon::processes_running("codex").unwrap_or_default();
    let pi = PiHome::from(
        std::env::var_os("PI_CODING_AGENT_DIR")
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from),
        std::env::home_dir(),
        std::env::var_os("PATH").as_deref(),
    );
    let pi_running = descant_daemon::processes_running("pi").unwrap_or_default();
    let mut out = std::io::stdout().lock();
    let mut s = Setup {
        descant,
        state: StateDir::at(root),
        claude_code,
        claude_running,
        codex,
        codex_running,
        pi,
        pi_running,
        out: &mut out,
    };
    let run = Run {
        yes: args.yes,
        no_wait: args.no_wait,
    };
    if args.remove {
        setup::remove(&mut s, run)
    } else {
        setup::setup(&mut s, run)
    }
}
