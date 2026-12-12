//! What a file is: its encoding, line endings, size, hash, and whether the
//! code panel may edit it (SDD 13.1, 21).

use std::io::Read;

use atlas_api::{Encoding, LineEnding, ReadOnlyReason};

/// Files over this many bytes open read-only (SDD 13.1: 5 MB).
pub const MAX_EDIT_BYTES: u64 = 5_000_000;
/// Files over this many lines open read-only (SDD 13.1).
pub const MAX_EDIT_LINES: u32 = 100_000;
/// Files over this many bytes are described but their text is not sent:
/// the webview's memory counts against SDD 19, and a huge file must never
/// bring the app down (SDD 21).
pub const MAX_SEND_BYTES: u64 = 64_000_000;
/// A NUL byte in this many first bytes marks a binary file.
pub const BINARY_PROBE: usize = 8192;

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// How the bytes become text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Not valid UTF-8: decoded with replacement characters (SDD 21).
    Lossy,
}

/// Everything Atlas knows about a file's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFacts {
    pub len: u64,
    pub lines: u32,
    pub decoding: Decoding,
    pub line_ending: LineEnding,
    pub read_only: Option<ReadOnlyReason>,
    pub binary: bool,
    /// BLAKE3 of the bytes on disk.
    pub hash: [u8; 32],
}

impl FileFacts {
    #[must_use]
    pub fn encoding(&self) -> Encoding {
        match self.decoding {
            Decoding::Utf8 => Encoding::Utf8,
            Decoding::Utf8Bom => Encoding::Utf8Bom,
            _ => Encoding::Other,
        }
    }

    /// The hash as 64 lowercase hex digits.
    #[must_use]
    pub fn hash_hex(&self) -> String {
        hex(&self.hash)
    }

    /// The text may be sent to the page.
    #[must_use]
    pub fn has_text(&self) -> bool {
        !self.binary && self.len <= MAX_SEND_BYTES
    }
}

/// `hash` as 64 lowercase hex digits.
#[must_use]
pub fn hex(hash: &[u8; 32]) -> String {
    blake3::Hash::from_bytes(*hash).to_hex().to_string()
}

/// BLAKE3 of `bytes`.
#[must_use]
pub fn hash(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

/// Counts of each kind of line ending, fed in chunks.
#[derive(Clone, Copy, Debug, Default)]
struct Endings {
    lf: u64,
    crlf: u64,
    cr: u64,
    /// The last byte seen was `\r`: a `\n` next makes it `\r\n`.
    pending_cr: bool,
    /// The last byte seen ended a line (or nothing was seen).
    at_line_start: bool,
    any: bool,
}

impl Endings {
    fn feed(&mut self, chunk: &[u8]) {
        for &b in chunk {
            match b {
                b'\n' if self.pending_cr => {
                    self.crlf += 1;
                    self.pending_cr = false;
                }
                b'\n' => self.lf += 1,
                b'\r' => {
                    if self.pending_cr {
                        self.cr += 1;
                    }
                    self.pending_cr = true;
                }
                _ => {
                    if self.pending_cr {
                        self.cr += 1;
                        self.pending_cr = false;
                    }
                }
            }
        }
        if let Some(&last) = chunk.last() {
            self.any = true;
            self.at_line_start = last == b'\n' || last == b'\r';
        }
    }

    fn finish(mut self) -> (LineEnding, u32) {
        if self.pending_cr {
            self.cr += 1;
        }
        let kinds = [
            (self.lf, LineEnding::Lf),
            (self.crlf, LineEnding::CrLf),
            (self.cr, LineEnding::Cr),
        ];
        let used: Vec<_> = kinds.iter().filter(|(n, _)| *n > 0).collect();
        let ending = match used.as_slice() {
            [] => LineEnding::None,
            [(_, e)] => *e,
            _ => LineEnding::Mixed,
        };
        let mut lines = self.lf + self.crlf + self.cr;
        if self.any && !self.at_line_start {
            lines += 1;
        }
        (ending, u32::try_from(lines).unwrap_or(u32::MAX))
    }
}

fn utf16(bytes: &[u8]) -> Option<Decoding> {
    match bytes {
        [0xFF, 0xFE, ..] => Some(Decoding::Utf16Le),
        [0xFE, 0xFF, ..] => Some(Decoding::Utf16Be),
        _ => None,
    }
}

fn read_only(
    binary: bool,
    len: u64,
    lines: u32,
    decoding: Decoding,
    writable: bool,
) -> Option<ReadOnlyReason> {
    if binary {
        Some(ReadOnlyReason::Binary)
    } else if len > MAX_EDIT_BYTES {
        Some(ReadOnlyReason::TooLarge)
    } else if lines > MAX_EDIT_LINES {
        Some(ReadOnlyReason::TooManyLines)
    } else if !matches!(decoding, Decoding::Utf8 | Decoding::Utf8Bom) {
        Some(ReadOnlyReason::NotUtf8)
    } else if !writable {
        Some(ReadOnlyReason::NotWritable)
    } else {
        None
    }
}

/// The facts of a file whose bytes are all in memory. `asset` says the
/// index classed it as an asset (an image, a font): such a file is binary
/// unless it is valid UTF-8 (an SVG or a Git LFS pointer opens as text).
/// `writable` is what the file system says.
#[must_use]
pub fn detect(bytes: &[u8], asset: bool, writable: bool) -> FileFacts {
    let len = bytes.len() as u64;
    let wide = utf16(bytes);
    let valid = std::str::from_utf8(bytes).is_ok();
    let probe = &bytes[..bytes.len().min(BINARY_PROBE)];
    let binary = wide.is_none() && (probe.contains(&0) || (asset && !valid));
    let decoding = match (valid, wide) {
        (true, _) if bytes.starts_with(UTF8_BOM) => Decoding::Utf8Bom,
        (true, _) => Decoding::Utf8,
        (false, Some(w)) => w,
        (false, None) => Decoding::Lossy,
    };
    let (line_ending, lines) = if binary {
        (LineEnding::None, 0)
    } else {
        let mut e = Endings {
            at_line_start: true,
            ..Endings::default()
        };
        match decoding {
            Decoding::Utf16Le | Decoding::Utf16Be => {
                e.feed(decode(bytes, decoding).as_bytes());
            }
            _ => e.feed(bytes),
        }
        e.finish()
    };
    FileFacts {
        len,
        lines,
        decoding,
        line_ending,
        read_only: read_only(binary, len, lines, decoding, writable),
        binary,
        hash: hash(bytes),
    }
}

/// The facts of a file too large to hold ([`MAX_SEND_BYTES`]), read once
/// in chunks from `reader`. Its encoding is judged from its first bytes.
pub fn detect_stream(
    mut reader: impl Read,
    asset: bool,
    writable: bool,
) -> std::io::Result<FileFacts> {
    let mut hasher = blake3::Hasher::new();
    let mut endings = Endings {
        at_line_start: true,
        ..Endings::default()
    };
    let mut head: Vec<u8> = Vec::with_capacity(BINARY_PROBE);
    let mut buf = vec![0u8; 1 << 20];
    let mut len = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let chunk = &buf[..n];
        hasher.update(chunk);
        endings.feed(chunk);
        let room = BINARY_PROBE - head.len();
        head.extend_from_slice(&chunk[..n.min(room)]);
        len += n as u64;
    }
    let wide = utf16(&head);
    // The probe may end inside a character: only an error before its end
    // counts.
    let valid = match std::str::from_utf8(&head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    };
    let binary = wide.is_none() && (head.contains(&0) || (asset && !valid));
    let decoding = match (valid, wide) {
        (true, _) if head.starts_with(UTF8_BOM) => Decoding::Utf8Bom,
        (true, _) => Decoding::Utf8,
        (false, Some(w)) => w,
        (false, None) => Decoding::Lossy,
    };
    let (line_ending, lines) = if binary {
        (LineEnding::None, 0)
    } else {
        endings.finish()
    };
    Ok(FileFacts {
        len,
        lines,
        decoding,
        line_ending,
        read_only: read_only(binary, len, lines, decoding, writable),
        binary,
        hash: *hasher.finalize().as_bytes(),
    })
}

/// The bytes as text, before line endings are touched: the byte-order mark
/// removed, UTF-16 decoded, anything invalid replaced (SDD 21).
#[must_use]
pub fn decode(bytes: &[u8], decoding: Decoding) -> String {
    match decoding {
        Decoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Decoding::Utf8Bom => String::from_utf8_lossy(&bytes[UTF8_BOM.len()..]).into_owned(),
        Decoding::Lossy => String::from_utf8_lossy(bytes).into_owned(),
        Decoding::Utf16Le | Decoding::Utf16Be => {
            let le = decoding == Decoding::Utf16Le;
            let units = bytes[2..].chunks(2).map(|c| match c {
                [a, b] if le => u16::from_le_bytes([*a, *b]),
                [a, b] => u16::from_be_bytes([*a, *b]),
                // An odd last byte.
                _ => 0xFFFD,
            });
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(b: &[u8]) -> FileFacts {
        detect(b, false, true)
    }

    #[test]
    fn line_endings() {
        let cases: &[(&[u8], LineEnding, u32)] = &[
            (b"", LineEnding::None, 0),
            (b"abc", LineEnding::None, 1),
            (b"a\nb\n", LineEnding::Lf, 2),
            (b"a\nb", LineEnding::Lf, 2),
            (b"a\r\nb\r\n", LineEnding::CrLf, 2),
            (b"a\rb\r", LineEnding::Cr, 2),
            (b"a\r\nb\n", LineEnding::Mixed, 2),
            (b"a\r\rb", LineEnding::Cr, 3),
            (b"\n\n\n", LineEnding::Lf, 3),
            (b"a\r", LineEnding::Cr, 1),
        ];
        for (bytes, ending, lines) in cases {
            let f = facts(bytes);
            assert_eq!((f.line_ending, f.lines), (*ending, *lines), "{bytes:?}");
        }
    }

    #[test]
    fn encodings_and_reasons() {
        let f = facts(b"\xEF\xBB\xBFfn main() {}\n");
        assert_eq!((f.encoding(), f.read_only), (Encoding::Utf8Bom, None));
        let f = facts(b"caf\xE9\n");
        assert_eq!(f.encoding(), Encoding::Other);
        assert_eq!(f.read_only, Some(ReadOnlyReason::NotUtf8));
        assert!(!f.binary && f.has_text());
        let f = facts(b"PK\x03\x04\0\0binary");
        assert!(f.binary && !f.has_text());
        assert_eq!(f.read_only, Some(ReadOnlyReason::Binary));
        // UTF-16 has NUL bytes but is text, read-only.
        let mut w = vec![0xFF, 0xFE];
        for u in "hi\r\nthere\r\n".encode_utf16() {
            w.extend_from_slice(&u.to_le_bytes());
        }
        let f = facts(&w);
        assert!(!f.binary);
        assert_eq!(f.read_only, Some(ReadOnlyReason::NotUtf8));
        assert_eq!((f.line_ending, f.lines), (LineEnding::CrLf, 2));
        assert_eq!(decode(&w, f.decoding), "hi\r\nthere\r\n");
        // An asset that is text opens; one that is not is binary.
        assert!(!detect(b"<svg/>\n", true, true).binary);
        assert!(detect(b"\x89PNG\r\n\x1a\n\xff", true, true).binary);
        assert!(!detect(b"\x89PNG\r\n\x1a\n\xff", false, true).binary);
        // Not writable on disk.
        assert_eq!(
            detect(b"x\n", false, false).read_only,
            Some(ReadOnlyReason::NotWritable)
        );
    }

    #[test]
    fn svg_lfs_pointer_utf16_and_nul_files() {
        // An SVG is an asset that is text: it opens, editable.
        let svg = detect(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n", true, true);
        assert!(!svg.binary && svg.read_only.is_none() && svg.has_text());
        // A Git LFS pointer under an image name opens as what it is.
        let lfs = b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 12345\n";
        let f = detect(lfs, true, true);
        assert!(!f.binary && f.read_only.is_none());
        assert_eq!((f.line_ending, f.lines), (LineEnding::Lf, 3));
        // UTF-16 big-endian with a byte-order mark: text, read-only.
        let mut be = vec![0xFE, 0xFF];
        for u in "x\ny".encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        let f = detect(&be, false, true);
        assert!(!f.binary && f.has_text());
        assert_eq!(
            (f.encoding(), f.read_only),
            (Encoding::Other, Some(ReadOnlyReason::NotUtf8))
        );
        assert_eq!(decode(&be, f.decoding), "x\ny");
        // A NUL byte in valid UTF-8 text makes it binary; past 8 KB it does not.
        let f = detect(b"abc\0def\n", false, true);
        assert!(f.binary && !f.has_text());
        assert_eq!(f.read_only, Some(ReadOnlyReason::Binary));
        let mut late = vec![b'a'; BINARY_PROBE];
        late.push(0);
        assert!(!detect(&late, false, true).binary);
    }

    #[test]
    fn size_and_line_limits() {
        let big = vec![b'a'; MAX_EDIT_BYTES as usize + 1];
        assert_eq!(facts(&big).read_only, Some(ReadOnlyReason::TooLarge));
        let edge = vec![b'a'; MAX_EDIT_BYTES as usize];
        assert_eq!(facts(&edge).read_only, None);
        let many = "x\n".repeat(MAX_EDIT_LINES as usize + 1);
        assert_eq!(
            facts(many.as_bytes()).read_only,
            Some(ReadOnlyReason::TooManyLines)
        );
        let ok = "x\n".repeat(MAX_EDIT_LINES as usize);
        assert_eq!(facts(ok.as_bytes()).read_only, None);
    }

    #[test]
    fn streaming_matches_in_memory() {
        let mut bytes = "line\r\n".repeat(400_000).into_bytes();
        bytes.extend_from_slice("é tail".as_bytes());
        let mem = facts(&bytes);
        // Small reads put `\r\n` and multi-byte characters across chunks.
        struct Trickle<'a>(&'a [u8]);
        impl Read for Trickle<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.len().min(buf.len()).min(4093);
                buf[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let streamed = detect_stream(Trickle(&bytes), false, true).unwrap();
        assert_eq!(streamed, mem);
    }
}
