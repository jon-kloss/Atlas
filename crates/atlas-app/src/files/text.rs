//! Between the bytes on disk and the text the editor holds (SDD 13.1:
//! "Saving writes the text exactly as edited. Line endings, encoding and
//! the final newline are preserved, and nothing is reformatted").
//!
//! The editor text has no byte-order mark, and a file whose endings are all
//! `\r\n` or all `\r` has them as `\n`. A file with mixed endings keeps
//! every `\r` as it is. [`from_editor_text`] is the exact inverse for every
//! UTF-8 file: `from_editor_text(to_editor_text(b)) == b`.

use atlas_api::LineEnding;

use super::detect::{Decoding, FileFacts, decode};

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// The editor text of a file whose bytes are `bytes` and facts `facts`.
#[must_use]
pub fn to_editor_text(bytes: &[u8], facts: &FileFacts) -> String {
    let text = decode(bytes, facts.decoding);
    match facts.line_ending {
        LineEnding::CrLf => text.replace("\r\n", "\n"),
        LineEnding::Cr => text.replace('\r', "\n"),
        LineEnding::Lf | LineEnding::Mixed | LineEnding::None => text,
    }
}

/// The bytes to write for editor text `text` of a file with facts `facts`.
/// Only for UTF-8 files (the others are never saved). Endings the user
/// typed are written in the file's own style; a file that had none takes
/// what the editor holds.
#[must_use]
pub fn from_editor_text(text: &str, facts: &FileFacts) -> Vec<u8> {
    let body = match facts.line_ending {
        LineEnding::CrLf => text.replace('\n', "\r\n"),
        LineEnding::Cr => text.replace('\n', "\r"),
        LineEnding::Lf | LineEnding::Mixed | LineEnding::None => text.to_owned(),
    };
    if facts.decoding == Decoding::Utf8Bom {
        let mut out = Vec::with_capacity(UTF8_BOM.len() + body.len());
        out.extend_from_slice(UTF8_BOM);
        out.extend_from_slice(body.as_bytes());
        out
    } else {
        body.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::super::detect::detect;
    use super::*;

    fn round_trip(bytes: &[u8]) {
        let facts = detect(bytes, false, true);
        let text = to_editor_text(bytes, &facts);
        assert_eq!(
            from_editor_text(&text, &facts),
            bytes,
            "{:?} via {text:?}",
            String::from_utf8_lossy(bytes)
        );
    }

    #[test]
    fn fixtures_round_trip() {
        for b in [
            &b""[..],
            b"\n",
            b"no newline",
            b"a\nb\n",
            b"a\nb",
            b"a\r\nb\r\n",
            b"a\r\nb",
            b"a\rb\r",
            b"a\r\nb\nc\rd",
            b"\r\n\r\n",
            b"\r",
            b"\xEF\xBB\xBF",
            b"\xEF\xBB\xBFx\r\ny",
            "日本語\r\n😀\r\n".as_bytes(),
        ] {
            round_trip(b);
        }
    }

    #[test]
    fn editor_text_shape() {
        let f = detect(b"\xEF\xBB\xBFa\r\nb\r\n", false, true);
        assert_eq!(to_editor_text(b"\xEF\xBB\xBFa\r\nb\r\n", &f), "a\nb\n");
        let f = detect(b"a\r\nb\n", false, true);
        assert_eq!(to_editor_text(b"a\r\nb\n", &f), "a\r\nb\n");
        // A line the user adds to a CRLF file is written with CRLF.
        let f = detect(b"a\r\n", false, true);
        assert_eq!(from_editor_text("a\nnew\n", &f), b"a\r\nnew\r\n");
    }

    /// A small deterministic generator (no new dependency): random UTF-8
    /// texts built from pieces chosen to hit every case.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            // xorshift64*
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
    }

    #[test]
    fn property_round_trip_every_utf8_input() {
        const PIECES: &[&str] = &[
            "a",
            "fn x() {}",
            " ",
            "\t",
            "\n",
            "\r\n",
            "\r",
            "\r\r",
            "\n\r",
            "é",
            "😀",
            "\u{FEFF}",
            "\u{2028}",
            "\0",
        ];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..20_000 {
            let mut s = String::new();
            if rng.next().is_multiple_of(4) {
                s.push('\u{FEFF}');
            }
            // Bias some cases to one ending so uniform files are common.
            let only = match rng.next() % 4 {
                0 => Some("\r\n"),
                1 => Some("\r"),
                _ => None,
            };
            for _ in 0..rng.next() % 24 {
                let p = PIECES[(rng.next() % PIECES.len() as u64) as usize];
                match (only, p) {
                    (Some(e), "\n" | "\r\n" | "\r" | "\r\r" | "\n\r") => s.push_str(e),
                    _ => s.push_str(p),
                }
            }
            round_trip(s.as_bytes());
        }
    }
}
