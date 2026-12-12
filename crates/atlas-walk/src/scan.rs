//! Cheap content facts gathered in the same read that hashes the file
//! (SDD 4.1 footprint, 18.2 stage 1).

use std::io::Read;
use std::path::Path;

/// Bytes of the file start checked for a NUL byte.
pub const BINARY_PROBE: usize = 8000;
/// Bytes of the file start kept for later rules.
pub const HEAD_LEN: usize = 128;
const BLOCK: usize = 64 * 1024;

thread_local! {
    /// One read buffer per worker thread, so small files do not pay to zero 64 KiB.
    static BUF: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Facts from one pass over a file's bytes.
///
/// Lines end at `\n`; an unterminated last line counts. A line is blank when
/// it holds only ASCII whitespace. `max_line_bytes` excludes the `\n`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentScan {
    /// A NUL byte in the first 8,000 bytes.
    pub binary: bool,
    pub total_lines: u32,
    pub non_blank_lines: u32,
    pub max_line_bytes: u32,
    pub head: [u8; HEAD_LEN],
    pub head_len: u16,
}

impl ContentScan {
    /// The first bytes of the file (at most 128).
    pub fn head(&self) -> &[u8] {
        &self.head[..usize::from(self.head_len)]
    }
}

/// Incremental scanner: feed blocks of any size, same result as one block.
#[derive(Default)]
pub struct Scanner {
    seen: usize,
    binary: bool,
    total: u32,
    non_blank: u32,
    max_line: u32,
    cur_len: u32,
    cur_has_text: bool,
    in_line: bool,
    head: Option<Box<[u8; HEAD_LEN]>>,
    head_len: usize,
}

impl Scanner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, buf: &[u8]) {
        if buf.is_empty() {
            return;
        }
        if self.head_len < HEAD_LEN {
            let h = self.head.get_or_insert_with(|| Box::new([0; HEAD_LEN]));
            let n = (HEAD_LEN - self.head_len).min(buf.len());
            h[self.head_len..self.head_len + n].copy_from_slice(&buf[..n]);
            self.head_len += n;
        }
        if self.seen < BINARY_PROBE && !self.binary {
            let n = (BINARY_PROBE - self.seen).min(buf.len());
            self.binary = buf[..n].contains(&0);
        }
        self.seen = self.seen.saturating_add(buf.len());

        let mut iter = memchr::memchr_iter(b'\n', buf);
        let Some(first) = iter.next() else {
            self.add_segment(buf);
            return;
        };
        // The first line may continue one from the previous block.
        self.add_segment(&buf[..first]);
        self.end_line();
        let mut start = first + 1;
        // Whole lines inside the block: locals only, no carried state.
        let (mut total, mut non_blank, mut max_line) = (0u32, 0u32, 0usize);
        for i in iter {
            let len = i - start;
            if len > max_line {
                max_line = len;
            }
            if len > 0
                && (!buf[start].is_ascii_whitespace()
                    || buf[start..i].iter().any(|b| !b.is_ascii_whitespace()))
            {
                non_blank += 1;
            }
            total += 1;
            start = i + 1;
        }
        self.total = self.total.saturating_add(total);
        self.non_blank = self.non_blank.saturating_add(non_blank);
        self.max_line = self.max_line.max(max_line.min(u32::MAX as usize) as u32);
        self.add_segment(&buf[start..]);
    }

    #[inline(always)]
    fn add_segment(&mut self, seg: &[u8]) {
        if seg.is_empty() {
            return;
        }
        self.in_line = true;
        self.cur_len = self
            .cur_len
            .saturating_add(seg.len().min(u32::MAX as usize) as u32);
        if !self.cur_has_text {
            // Most lines start with text: test that byte before looping.
            self.cur_has_text =
                !seg[0].is_ascii_whitespace() || seg.iter().any(|b| !b.is_ascii_whitespace());
        }
    }

    #[inline(always)]
    fn end_line(&mut self) {
        self.total = self.total.saturating_add(1);
        if self.cur_has_text {
            self.non_blank = self.non_blank.saturating_add(1);
        }
        self.max_line = self.max_line.max(self.cur_len);
        self.cur_len = 0;
        self.cur_has_text = false;
        self.in_line = false;
    }

    pub fn finish(mut self) -> ContentScan {
        if self.in_line {
            self.end_line();
        }
        let mut head = [0u8; HEAD_LEN];
        if let Some(h) = &self.head {
            head = **h;
        }
        ContentScan {
            binary: self.binary,
            total_lines: self.total,
            non_blank_lines: self.non_blank,
            max_line_bytes: self.max_line,
            head,
            head_len: self.head_len as u16,
        }
    }
}

/// Scan a byte slice in one go.
pub fn scan_bytes(bytes: &[u8]) -> ContentScan {
    let mut s = Scanner::new();
    s.update(bytes);
    s.finish()
}

/// Read `path` once, in 64 KiB blocks, feeding BLAKE3 and the scanner.
/// Returns the digest, the byte count and the scan.
pub fn hash_and_scan(path: &Path) -> std::io::Result<([u8; 32], u64, ContentScan)> {
    let mut f = std::fs::File::open(path)?;
    let mut h = blake3::Hasher::new();
    let mut s = Scanner::new();
    let mut n = 0u64;
    BUF.with(|cell| {
        let mut buf = cell.borrow_mut();
        buf.resize(BLOCK, 0);
        loop {
            let k = match f.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(k) => k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            };
            h.update(&buf[..k]);
            s.update(&buf[..k]);
            n += k as u64;
        }
    })?;
    Ok((*h.finalize().as_bytes(), n, s.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(b: &[u8]) -> (u32, u32, u32) {
        let s = scan_bytes(b);
        (s.total_lines, s.non_blank_lines, s.max_line_bytes)
    }

    #[test]
    fn line_counts() {
        assert_eq!(counts(b""), (0, 0, 0));
        assert_eq!(counts(b"\n"), (1, 0, 0));
        assert_eq!(counts(b"a\nb\n"), (2, 2, 1));
        assert_eq!(counts(b"a\nb"), (2, 2, 1));
        assert_eq!(counts(b"a\r\n\r\nbcd\r\n"), (3, 2, 4));
        assert_eq!(counts(b"  \t\n \n"), (2, 0, 3));
        assert_eq!(counts(b"   "), (1, 0, 3));
        assert_eq!(counts(b"\n\nx"), (3, 1, 1));
    }

    #[test]
    fn matches_wc_plus_unterminated() {
        let data = b"one\ntwo\n\nthree";
        let wc = data.iter().filter(|&&b| b == b'\n').count() as u32;
        assert_eq!(scan_bytes(data).total_lines, wc + 1);
    }

    #[test]
    fn binary_probe() {
        assert!(scan_bytes(b"ab\0cd").binary);
        assert!(!scan_bytes(b"abcd").binary);
        let mut late = vec![b'a'; BINARY_PROBE];
        late.push(0);
        assert!(!scan_bytes(&late).binary);
        let mut edge = vec![b'a'; BINARY_PROBE - 1];
        edge.push(0);
        assert!(scan_bytes(&edge).binary);
    }

    #[test]
    fn split_blocks_give_same_result() {
        let mut data = Vec::new();
        for i in 0..400 {
            data.extend_from_slice(format!("line {i} {}\r\n", "x".repeat(i % 37)).as_bytes());
            if i % 7 == 0 {
                data.extend_from_slice(b"   \n");
            }
        }
        data.extend_from_slice(b"tail");
        let whole = scan_bytes(&data);
        for size in [1usize, 2, 3, 5, 64, 511, 512, 513, 8000] {
            let mut s = Scanner::new();
            for c in data.chunks(size) {
                s.update(c);
            }
            assert_eq!(s.finish(), whole, "chunk {size}");
        }
    }

    #[test]
    fn head_is_first_128() {
        let data: Vec<u8> = (0..1000u32).map(|i| b'a' + (i % 26) as u8).collect();
        let s = scan_bytes(&data);
        assert_eq!(s.head(), &data[..128]);
        assert_eq!(scan_bytes(b"hi").head(), b"hi");
    }
}
