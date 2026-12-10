//! The `codex` a Codex session's hook names to the daemon: the one its `PATH` finds, as the
//! shell finds it, relative and empty entries included (FEAT-003 design, "Waking").

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use descant_protocol::codex_program_in;

fn codex_in(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let file = dir.join("codex");
    std::fs::write(&file, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn the_first_codex_on_the_path_is_found_relative_entries_from_the_working_directory() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("work");
    let other = root.path().join("usr-bin");
    codex_in(&cwd.join("bin"));
    codex_in(&other);
    let found = |path: &str| codex_program_in(&OsString::from(path), &cwd);
    let with = |first: &str| format!("{first}:{}", other.display());

    let relative = found(&with("./bin")).unwrap();
    assert!(Path::new(&relative).is_absolute(), "{relative}");
    assert_eq!(
        std::fs::canonicalize(&relative).unwrap(),
        std::fs::canonicalize(cwd.join("bin/codex")).unwrap()
    );
    assert_eq!(
        found(&with("bin")).map(|f| std::fs::canonicalize(f).unwrap()),
        Some(std::fs::canonicalize(cwd.join("bin/codex")).unwrap())
    );
    // An empty entry is the working directory, which has none: the next entry's.
    assert_eq!(
        found(&with("")),
        Some(other.join("codex").display().to_string())
    );
    codex_in(&cwd);
    assert_eq!(
        found(&with("")).map(|f| std::fs::canonicalize(f).unwrap()),
        Some(std::fs::canonicalize(cwd.join("codex")).unwrap())
    );
    assert_eq!(found("/nonexistent"), None);
    // A file that cannot be run is passed over.
    let plain = root.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    std::fs::write(plain.join("codex"), "").unwrap();
    assert_eq!(
        found(&format!("{}:{}", plain.display(), other.display())),
        Some(other.join("codex").display().to_string())
    );
}
