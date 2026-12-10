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
    let mut out = std::io::stdout().lock();
    let mut s = homes(state, &mut out)?;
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

/// The Human's agents as this process's environment places them, for this state directory,
/// saying what is done to `out`.
pub(crate) fn homes<'a>(
    state: &StateDir,
    out: &'a mut dyn std::io::Write,
) -> Result<Setup<'a>, String> {
    let root = std::path::absolute(state.root())
        .map_err(|e| format!("the state directory {}: {e}", state.root().display()))?;
    let descant =
        std::env::current_exe().map_err(|e| format!("finding the descant binary: {e}"))?;
    let path = std::env::var_os("PATH");
    let dir = |name: &str| {
        std::env::var_os(name)
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from)
    };
    let running = |program: &str| descant_daemon::processes_running(program).unwrap_or_default();
    Ok(Setup {
        descant,
        state: StateDir::at(root),
        claude_code: ClaudeCodeHome::from(
            dir("CLAUDE_CONFIG_DIR"),
            std::env::home_dir(),
            path.as_deref(),
        ),
        claude_running: running("claude"),
        codex: CodexHome::from(dir("CODEX_HOME"), std::env::home_dir(), path.as_deref()),
        codex_running: running("codex"),
        pi: PiHome::from(
            dir("PI_CODING_AGENT_DIR"),
            std::env::home_dir(),
            path.as_deref(),
        ),
        pi_running: running("pi"),
        out,
    })
}
