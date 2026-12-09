//! An interactive program in a pseudo-terminal, typed into like a person (FEAT-003 design,
//! "Verification"). The program runs under `setsid -c`, so the terminal is its controlling one,
//! and everything it draws is kept, so a test can wait for text on the screen.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

pub struct Terminal {
    child: Child,
    master: File,
    drawn: Arc<Mutex<Vec<u8>>>,
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal")
            .field("pid", &self.child.id())
            .finish_non_exhaustive()
    }
}

impl Terminal {
    /// Starts `program` with `args` and the settings of `command` (its directory and
    /// environment) in a new terminal of 50 rows and 160 columns.
    pub fn spawn(command: &Command) -> Self {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
            .expect("a pseudo-terminal");
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let name = ptsname(&master, Vec::new()).unwrap();
        tcsetwinsize(
            &master,
            Winsize {
                ws_row: 50,
                ws_col: 160,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        let slave = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(rustix::fs::OFlags::NOCTTY.bits().cast_signed())
            .open(name.to_str().unwrap())
            .unwrap();

        let mut run = Command::new("setsid");
        run.arg("-c")
            .arg(command.get_program())
            .args(command.get_args());
        if let Some(dir) = command.get_current_dir() {
            run.current_dir(dir);
        }
        for (key, value) in command.get_envs() {
            match value {
                Some(value) => run.env(key, value),
                None => run.env_remove(key),
            };
        }
        let child = run
            .env("TERM", "xterm-256color")
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave))
            .spawn()
            .expect("setsid and the program");

        let master = File::from(master);
        let drawn = Arc::new(Mutex::new(Vec::new()));
        let mut reader = master.try_clone().unwrap();
        let into = Arc::clone(&drawn);
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            // The terminal's end gives an error once the program has closed it.
            while let Ok(n @ 1..) = reader.read(&mut buffer) {
                into.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend_from_slice(&buffer[..n]);
            }
        });
        Self {
            child,
            master,
            drawn,
        }
    }

    /// Types `text` a character at a time, as a person does, then Enter.
    pub fn type_line(&mut self, text: &str) {
        for c in text.chars() {
            let mut bytes = [0u8; 4];
            self.master
                .write_all(c.encode_utf8(&mut bytes).as_bytes())
                .unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        std::thread::sleep(Duration::from_millis(400));
        self.key(b"\r");
    }

    /// Presses a key: `b"\x1b"` Escape, `b"\r"` Enter, `b"\x03"` Ctrl-C, `b"\x04"` Ctrl-D.
    pub fn key(&mut self, bytes: &[u8]) {
        self.master.write_all(bytes).unwrap();
        self.master.flush().unwrap();
    }

    /// How many bytes the program has drawn so far, to wait for text drawn after a point.
    pub fn mark(&self) -> usize {
        self.drawn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// The text drawn since `mark`, without the terminal's control sequences.
    pub fn text_since(&self, mark: usize) -> String {
        let drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        plain(&drawn[mark.min(drawn.len())..])
    }

    /// Waits until `found` holds for the text drawn since `mark`, at most `wait`.
    pub fn wait_for(&self, mark: usize, wait: Duration, found: impl Fn(&str) -> bool) -> bool {
        let deadline = Instant::now() + wait;
        loop {
            if found(&self.text_since(mark)) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The pid of `setsid`, which became the program.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Whether the program has ended.
    pub fn ended(&mut self) -> bool {
        self.child.try_wait().unwrap().is_some()
    }

    /// Ends the program, as closing its terminal window would.
    pub fn close(&mut self) {
        let _ = Command::new("kill")
            .args(["-HUP", &self.child.id().to_string()])
            .status();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.ended() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if !self.ended() {
            self.close();
        }
    }
}

/// `drawn` without the terminal's control sequences: CSI, OSC and two-byte escapes.
pub fn plain(drawn: &[u8]) -> String {
    let text = String::from_utf8_lossy(drawn);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            if c == '\r' {
                out.push('\n');
            } else if !c.is_control() || c == '\n' {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => {
                // Parameters and intermediates, up to a final byte in @..~; a cursor move
                // stands for a space, so words drawn apart stay apart.
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        if matches!(c, 'C' | 'G' | 'H' | 'B') {
                            out.push(' ');
                        }
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}
