//! Git LFS pointer files (SDD 21): a small text file naming the real content.

/// Pointers are at most this many bytes; anything larger is not one.
pub const MAX_POINTER_BYTES: u64 = 1024;
const VERSION_LINE: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// True if `head` (the start of a file) begins like a pointer.
pub fn looks_like_pointer(head: &[u8]) -> bool {
    head.starts_with(VERSION_LINE)
}

/// The recorded size of the real content, if `bytes` is a pointer: it starts
/// with the version line and holds a `size <n>` line.
pub fn parse_pointer(bytes: &[u8]) -> Option<u64> {
    if bytes.len() as u64 >= MAX_POINTER_BYTES || !looks_like_pointer(bytes) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    text.lines().find_map(|l| {
        let n = l.strip_prefix("size ")?;
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n.parse().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_pointer() {
        let p = b"version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 12345\n";
        assert_eq!(parse_pointer(p), Some(12345));
    }

    #[test]
    fn rejects_lookalikes() {
        assert_eq!(
            parse_pointer(b"version https://git-lfs.github.com/spec/v1\n"),
            None
        );
        assert_eq!(parse_pointer(b"hello\nsize 3\n"), None);
        assert_eq!(
            parse_pointer(b"version https://git-lfs.github.com/spec/v1\nsize x\n"),
            None
        );
        let mut big = b"version https://git-lfs.github.com/spec/v1\nsize 3\n".to_vec();
        big.resize(2048, b' ');
        assert_eq!(parse_pointer(&big), None);
    }
}
