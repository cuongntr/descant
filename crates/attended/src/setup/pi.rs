//! Setup and removal for pi (FEAT-003 design, "Setup and removal"): the loader
//! `extensions/descant.js` in pi's agent directory, which runs Descant's extension,
//! `pi/descant-pi.js` in the state directory, in every pi session. Setup writes the extension
//! from its binary as well, so pi has Descant's tools before any daemon has run; each daemon
//! start writes it again.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use descant_protocol::StateDir;

use super::{
    Backup, Ours, Setup, backup_listed, backup_once, crash_point, remove_checked, say,
    write_bytes_checked,
};

/// The backup's name of pi's loader.
pub(super) const LOADER_BACKUP: &str = "pi-descant.js";

/// The first line of a loader of Descant's.
const FIRST_LINE: &str = "// descant loader";

/// The line of a loader that names its state directory, before the path as a JSON string.
const STATE_LINE: &str = "const stateDir = ";

/// Where pi keeps what setup changes, as its own variable places it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PiHome {
    /// `extensions/descant.js` in `PI_CODING_AGENT_DIR`, else in `~/.pi/agent`.
    pub loader: PathBuf,
    /// The `pi` program `PATH` finds, if any.
    pub program: Option<PathBuf>,
}

impl PiHome {
    /// pi's agent directory given `PI_CODING_AGENT_DIR`, `HOME` and `PATH`; `None` without one.
    #[must_use]
    pub fn from(
        agent_dir: Option<PathBuf>,
        home: Option<PathBuf>,
        path: Option<&OsStr>,
    ) -> Option<Self> {
        let program = path.and_then(|path| {
            std::env::split_paths(path)
                .map(|dir| dir.join("pi"))
                .find(|candidate| candidate.is_file())
        });
        let dir = match (agent_dir, home) {
            (Some(dir), _) => dir,
            (None, Some(home)) => home.join(".pi").join("agent"),
            (None, None) => return None,
        };
        Some(Self {
            loader: dir.join("extensions").join("descant.js"),
            program,
        })
    }

    /// pi's agent directory.
    fn agent_dir(&self) -> Option<&Path> {
        self.loader.parent()?.parent()
    }

    /// Whether pi is there to set up: on `PATH`, or its agent directory present.
    pub(super) fn found(&self) -> bool {
        self.program.is_some() || self.agent_dir().is_some_and(Path::exists)
    }
}

/// The loader setup writes for `ours`.
fn loader(ours: &Ours, state: &StateDir) -> String {
    let text = |value: &str| serde_json::to_string(value).expect("a string is JSON");
    format!(
        "{FIRST_LINE}\n\
         // Written by `descant setup`; `descant setup --remove` takes it out. It runs Descant's\n\
         // extension in each pi session you start, so that the session can attend Descant's teams.\n\
         import {{ pathToFileURL }} from \"node:url\";\n\
         {STATE_LINE}{};\n\
         const descant = {};\n\
         const extension = {};\n\
         export default async function (pi) {{\n  \
           const {{ default: load }} = await import(pathToFileURL(extension).href);\n  \
           load(pi, {{ stateDir, descant }});\n\
         }}\n",
        text(&ours.state),
        text(&ours.descant),
        text(&state.pi_extension().to_string_lossy()),
    )
}

/// What a `descant.js` is.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Loader {
    /// Not a loader of Descant's.
    Other,
    /// A loader of Descant's that names no state directory setup can read.
    Unnamed,
    /// A loader of Descant's for this state directory.
    Names(String),
}

pub(super) fn loader_state(bytes: &[u8]) -> Loader {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Loader::Other;
    };
    let mut lines = text.lines();
    if lines.next() != Some(FIRST_LINE) {
        return Loader::Other;
    }
    lines
        .find_map(|line| {
            let value = line.strip_prefix(STATE_LINE)?.strip_suffix(';')?;
            serde_json::from_str::<String>(value).ok()
        })
        .map_or(Loader::Unnamed, Loader::Names)
}

pub(super) fn read_loader(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}

/// What setup will do for pi.
pub(super) struct PiPlan {
    pub(super) home: PiHome,
    /// The loader as setup read it; `None` when it is absent.
    read: Option<Vec<u8>>,
    /// The loader to write, when Descant's is not there.
    pub(super) new_loader: Option<String>,
}

impl PiPlan {
    /// What setup adds to `home`, refusing a `descant.js` not of Descant's form or naming
    /// another state directory.
    pub(super) fn new(ours: &Ours, state: &StateDir, home: PiHome) -> Result<Self, String> {
        let read = read_loader(&home.loader)?;
        let new_loader = match read.as_deref().map(loader_state) {
            None => Some(loader(ours, state)),
            Some(Loader::Names(named)) if named == ours.state => None,
            Some(Loader::Names(_)) => {
                return Err(format!(
                    "pi: {} is Descant's loader for another state directory; setup changes \
                     nothing for pi",
                    home.loader.display()
                ));
            }
            Some(Loader::Other | Loader::Unnamed) => {
                return Err(format!(
                    "pi: {} is there and is not Descant's loader (its first line is not `{FIRST_LINE}`, \
                     or it names no state directory); setup changes nothing for pi",
                    home.loader.display()
                ));
            }
        };
        Ok(Self {
            home,
            read,
            new_loader,
        })
    }

    /// Says what setup adds, and what is there already.
    pub(super) fn list(&self, s: &mut Setup<'_>) -> Result<(), String> {
        say(s, "pi:")?;
        let extension = s.state.pi_extension();
        say!(
            s,
            "  {}: Descant's extension, written from this binary (and again at each daemon start)",
            extension.display()
        )?;
        if self.new_loader.is_some() {
            say!(
                s,
                "  {}: adds the loader of Descant's extension",
                self.home.loader.display()
            )?;
        } else {
            say!(
                s,
                "  {}: Descant's loader is there",
                self.home.loader.display()
            )?;
        }
        backup_listed(s, LOADER_BACKUP)
    }

    /// Writes the extension, backs the loader up once, then writes it unless pi's directory
    /// changed it meanwhile.
    pub(super) fn apply(&self, s: &Setup<'_>) -> Result<(), String> {
        write_extension(&s.state)?;
        crash_point("setup-pi-extension");
        backup_once(&s.state, &self.home.loader, LOADER_BACKUP)?;
        crash_point("setup-backup-pi-loader");
        if let Some(text) = &self.new_loader {
            write_bytes_checked(&self.home.loader, self.read.as_deref(), text.as_bytes())?;
            crash_point("setup-pi-loader");
        }
        Ok(())
    }
}

/// Writes Descant's extension for pi from this binary into the state directory: a new file,
/// 0600, renamed into place.
fn write_extension(state: &StateDir) -> Result<(), String> {
    let path = state.pi_extension();
    let written = (|| -> io::Result<()> {
        let dir = path.parent().expect("the extension is in a directory");
        fs::create_dir_all(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let tmp = dir.join(".descant-pi.js.setup");
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(descant_agents::pi::EXTENSION.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, &path)
    })();
    written.map_err(|e| format!("writing {}: {e}", path.display()))
}

/// What removal finds of Descant's in pi's agent directory.
pub(super) struct PiRemoval {
    pub(super) home: PiHome,
    /// The loader of Descant's naming this state directory, as read.
    found: Option<Vec<u8>>,
}

impl PiRemoval {
    /// Descant's loader naming this state directory in `home`, if it is there.
    pub(super) fn new(ours: &Ours, home: PiHome) -> Result<Self, String> {
        let found = read_loader(&home.loader)?
            .filter(|bytes| loader_state(bytes) == Loader::Names(ours.state.clone()));
        Ok(Self { home, found })
    }

    /// Says what removal takes out.
    pub(super) fn list(&self, s: &mut Setup<'_>) -> Result<(), String> {
        say(s, "pi:")?;
        if self.found.is_some() {
            say!(
                s,
                "  {}: takes out the loader of Descant's extension",
                self.home.loader.display()
            )
        } else {
            say!(
                s,
                "  {}: no loader of Descant's",
                self.home.loader.display()
            )
        }
    }

    /// Takes out the loader found, unless it changed since.
    pub(super) fn apply(&self) -> Result<(), String> {
        if let Some(bytes) = &self.found {
            remove_checked(&self.home.loader, Some(bytes))?;
            crash_point("remove-pi-loader");
        }
        Ok(())
    }

    /// Says whether the loader is as it was before setup.
    pub(super) fn differences(&self, s: &mut Setup<'_>) -> Result<(), String> {
        let now = read_loader(&self.home.loader)?;
        let same = match Backup::read(&s.state, LOADER_BACKUP)? {
            Backup::None => return Ok(()),
            Backup::Absent => now.is_none(),
            Backup::Bytes(bytes) => now.as_deref() == Some(bytes.as_slice()),
        };
        if same {
            say!(
                s,
                "  {}: as it was before setup",
                self.home.loader.display()
            )
        } else {
            say!(
                s,
                "  {}: differs from its backup: written since setup, or Descant's loader there \
                 before it",
                self.home.loader.display()
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loader_names_its_state_directory_and_reads_back() {
        let ours = Ours {
            descant: "/opt/my \"tools\"/descant".into(),
            state: "/home/u/it's state".into(),
        };
        let state = StateDir::at("/home/u/it's state");
        let text = loader(&ours, &state);
        assert!(text.starts_with("// descant loader\n"), "{text}");
        assert_eq!(
            loader_state(text.as_bytes()),
            Loader::Names("/home/u/it's state".to_owned())
        );
        assert_eq!(loader_state(b"export default () => {}\n"), Loader::Other);
        assert_eq!(
            loader_state(b"// descant loader\nconst x = 1;\n"),
            Loader::Unnamed
        );
    }
}
