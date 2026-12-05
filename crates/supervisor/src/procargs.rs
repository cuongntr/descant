//! Reading the `KERN_PROCARGS2` block macOS gives for a process. Platform-independent, so its
//! tests run everywhere.

/// The environment entries of a `KERN_PROCARGS2` block: an argument count, the program path,
/// NUL bytes of padding, that many arguments and then the environment, each NUL-terminated,
/// the environment ended by an empty entry.
///
/// The padding cannot be told apart from empty arguments right after it; like macOS's own `ps`,
/// this reads them as padding. A process started with an empty first argument then has its
/// first environment entry read as an argument, and a tag there is missed: such a process is
/// still found by its session.
pub(crate) fn environment(block: &[u8]) -> impl Iterator<Item = &[u8]> {
    let argc = block
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, |b| usize::try_from(i32::from_ne_bytes(b)).unwrap_or(0));
    let rest = block.get(4..).unwrap_or_default();
    let mut entries = rest.split(|byte| *byte == 0);
    // The program path; then the padding, which shows as empty entries.
    let _ = entries.next();
    let mut entries = entries.skip_while(|entry| entry.is_empty());
    for _ in 0..argc {
        let _ = entries.next();
    }
    entries.take_while(|entry| !entry.is_empty())
}

#[cfg(test)]
mod tests {
    use super::environment;

    fn block(argc: i32, rest: &[u8]) -> Vec<u8> {
        let mut block = argc.to_ne_bytes().to_vec();
        block.extend_from_slice(rest);
        block
    }

    fn read(block: &[u8]) -> Vec<String> {
        environment(block)
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    }

    #[test]
    fn the_environment_follows_the_padding_and_the_arguments() {
        let b = block(
            2,
            b"/bin/agent\0\0\0\0\0\0agent\0-p\0HOME=/h\0DESCANT_WORKER=w-1\0\0ptr_munge=x\0",
        );
        assert_eq!(read(&b), ["HOME=/h", "DESCANT_WORKER=w-1"]);
    }

    #[test]
    fn a_short_or_empty_block_has_no_environment() {
        assert_eq!(read(&[]), Vec::<String>::new());
        assert_eq!(read(&block(3, b"/bin/agent\0a\0")), Vec::<String>::new());
    }

    #[test]
    fn an_empty_argument_inside_the_list_is_kept() {
        let b = block(3, b"/bin/agent\0\0\0agent\0\0-p\0X=1\0\0");
        assert_eq!(read(&b), ["X=1"]);
    }
}
