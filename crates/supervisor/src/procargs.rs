//! Reading the `KERN_PROCARGS2` block macOS gives for a process. Platform-independent, so its
//! tests run everywhere.

/// The entries of a `KERN_PROCARGS2` block after the program path: its arguments, then its
/// environment, then what the system adds, each NUL-terminated.
///
/// The block is an argument count, the program path, NUL bytes of padding, the arguments and
/// the environment. The padding cannot be told apart from empty arguments right after it, so
/// where the environment starts cannot be known for sure; every entry is given instead. A
/// process that has `DESCANT_WORKER=<tag>` as an argument is then taken for the worker's; a
/// tag is the daemon's own name for one worker, so only a process that copies it does that.
pub(crate) fn entries(block: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut entries = block.get(4..).unwrap_or_default().split(|byte| *byte == 0);
    // The program path.
    let _ = entries.next();
    entries.filter(|entry| !entry.is_empty())
}

#[cfg(test)]
mod tests {
    use super::entries;

    fn read(block: &[u8]) -> Vec<String> {
        entries(block)
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    }

    #[test]
    fn every_entry_after_the_program_path_is_given() {
        let mut block = 2_i32.to_ne_bytes().to_vec();
        block.extend_from_slice(b"/bin/agent\0\0\0\0agent\0\0HOME=/h\0DESCANT_WORKER=w-1\0\0x=1\0");
        assert_eq!(
            read(&block),
            ["agent", "HOME=/h", "DESCANT_WORKER=w-1", "x=1"]
        );
    }

    #[test]
    fn a_short_block_has_no_entries() {
        assert_eq!(read(&[]), Vec::<String>::new());
        assert_eq!(read(&[1, 0, 0, 0]), Vec::<String>::new());
        assert_eq!(read(b"\x01\0\0\0/bin/agent"), Vec::<String>::new());
    }
}
