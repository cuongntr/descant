//! Reading a score's prompt files (FEAT-004 design, "Role cards"): only regular files inside the
//! score's directory, reached without following a link, read up to the limit (AC-021).

use std::os::unix::fs::symlink;

use descant_client::read_prompt_files;

fn read(dir: &std::path::Path, path: &str, limit: usize) -> Result<String, String> {
    read_prompt_files(dir, &[path.to_owned()], limit)
        .remove(path)
        .unwrap()
}

/// A hard link inside the directory is a regular file there, and is read: the design rules out
/// links that are followed, not files with several names.
#[test]
fn ac_021_only_a_regular_file_inside_the_scores_directory_is_read() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("scores");
    std::fs::create_dir_all(dir.join("cards")).unwrap();
    std::fs::write(dir.join("lead.md"), "Plan the work.").unwrap();
    std::fs::write(dir.join("cards/peer.md"), "Write it.").unwrap();
    std::fs::write(root.path().join("secret"), "outside").unwrap();
    std::fs::write(dir.join("big.md"), "x".repeat(101)).unwrap();
    std::fs::write(dir.join("binary.md"), [0xff, 0xfe, 0x00]).unwrap();
    std::fs::create_dir(dir.join("adir")).unwrap();
    symlink(root.path().join("secret"), dir.join("link.md")).unwrap();
    symlink(dir.join("cards"), dir.join("linked")).unwrap();
    rustix::fs::mknodat(
        rustix::fs::CWD,
        dir.join("fifo.md"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();

    assert_eq!(read(&dir, "lead.md", 100), Ok("Plan the work.".into()));
    assert_eq!(read(&dir, "cards/peer.md", 100), Ok("Write it.".into()));
    assert_eq!(read(&dir, "big.md", 101), Ok("x".repeat(101)));
    for (path, why) in [
        ("../secret", "not inside"),
        ("/etc/hostname", "not inside"),
        ("./lead.md", "not inside"),
        ("cards//peer.md", "not inside"),
        ("link.md", "symbolic link"),
        ("linked/peer.md", "symbolic link"),
        ("lead.md/x", "not a directory"),
        ("missing.md", "does not exist"),
        ("adir", "not a regular file"),
        ("fifo.md", "not a regular file"),
        ("big.md", "over 100 bytes"),
        ("binary.md", "not UTF-8"),
    ] {
        let got = read(&dir, path, 100);
        assert!(
            got.as_ref().is_err_and(|e| e.contains(why)),
            "{path}: {got:?}"
        );
    }
}
