//! Repository-relative paths, compared by bytes (SDD 21).

use std::borrow::Cow;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, Serialize, Serializer};

use crate::{AtlasError, Result};

/// A path relative to the repository root: `/` separators, no leading or
/// trailing `/`, no empty, `.` or `..` segments, no NUL byte. The empty
/// path is the root itself. Compared, ordered and hashed by bytes, so the
/// order is the same on every system.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoPath(Box<[u8]>);

impl RepoPath {
    /// The repository root (the empty path).
    pub fn root() -> RepoPath {
        RepoPath::default()
    }

    /// A path from its bytes, checked against the rules above.
    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Result<RepoPath> {
        let bytes = bytes.into();
        validate(&bytes)?;
        Ok(RepoPath(bytes.into_boxed_slice()))
    }

    /// A path from a path relative to the root as the OS gave it. On Unix
    /// the bytes are kept as they are; elsewhere the OS encoding is used
    /// (WTF-8 on Windows) with `\` turned into `/`.
    pub fn from_rel_os(path: &Path) -> Result<RepoPath> {
        if path.has_root() || path.components().any(|c| matches!(c, Component::Prefix(_))) {
            return Err(invalid(&os_path_bytes(path), "is absolute"));
        }
        RepoPath::from_bytes(os_path_bytes(path).into_owned())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The path below `root` on this system. On Windows a `\` byte inside a
    /// segment (legal on Unix, never in a Windows file name) becomes a
    /// separator; such a file cannot be checked out on Windows anyway.
    pub fn to_os(&self, root: &Path) -> PathBuf {
        if self.is_root() {
            return root.to_path_buf();
        }
        root.join(os_from_bytes(&self.0))
    }

    /// The containing directory; the root for a top-level entry, `None` for
    /// the root.
    pub fn parent(&self) -> Option<RepoPath> {
        if self.is_root() {
            return None;
        }
        let end = self.0.iter().rposition(|b| *b == b'/').unwrap_or(0);
        Some(RepoPath(self.0[..end].into()))
    }

    /// The last segment, `None` for the root.
    pub fn file_name(&self) -> Option<&[u8]> {
        self.components().next_back()
    }

    /// The segments in order; none for the root.
    pub fn components(&self) -> impl DoubleEndedIterator<Item = &[u8]> {
        self.0.split(|b| *b == b'/').filter(|s| !s.is_empty())
    }

    /// This path with one more segment.
    pub fn join(&self, segment: &[u8]) -> Result<RepoPath> {
        if segment.is_empty() {
            return Err(invalid(&self.0, "joined with an empty segment"));
        }
        if segment.contains(&b'/') {
            return Err(invalid(segment, "segment contains '/'"));
        }
        let mut bytes = Vec::with_capacity(self.0.len() + 1 + segment.len());
        bytes.extend_from_slice(&self.0);
        if !self.is_root() {
            bytes.push(b'/');
        }
        bytes.extend_from_slice(segment);
        RepoPath::from_bytes(bytes)
    }

    /// True if `self` is `other` or below it.
    pub fn starts_with(&self, other: &RepoPath) -> bool {
        other.is_root()
            || (self.0.starts_with(&other.0)
                && (self.0.len() == other.0.len() || self.0[other.0.len()] == b'/'))
    }

    /// A lossy form for people only (invalid UTF-8 becomes U+FFFD). Never
    /// use it as a key.
    pub fn display(&self) -> impl fmt::Display + '_ {
        DisplayLossy(&self.0)
    }
}

impl fmt::Debug for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RepoPath({:?})", String::from_utf8_lossy(&self.0))
    }
}

struct DisplayLossy<'a>(&'a [u8]);

impl fmt::Display for DisplayLossy<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&String::from_utf8_lossy(self.0), f)
    }
}

impl TryFrom<&str> for RepoPath {
    type Error = AtlasError;
    fn try_from(s: &str) -> Result<RepoPath> {
        RepoPath::from_bytes(s.as_bytes())
    }
}

impl TryFrom<&[u8]> for RepoPath {
    type Error = AtlasError;
    fn try_from(b: &[u8]) -> Result<RepoPath> {
        RepoPath::from_bytes(b)
    }
}

impl Serialize for RepoPath {
    /// Human-readable formats get a string when the path is valid UTF-8
    /// and bytes otherwise; binary formats always get bytes.
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match std::str::from_utf8(&self.0) {
            Ok(text) if s.is_human_readable() => s.serialize_str(text),
            _ => s.serialize_bytes(&self.0),
        }
    }
}

impl<'de> Deserialize<'de> for RepoPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<RepoPath, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = RepoPath;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a repository-relative path as bytes or a string")
            }
            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> std::result::Result<RepoPath, E> {
                RepoPath::from_bytes(v).map_err(E::custom)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<RepoPath, E> {
                self.visit_bytes(v.as_bytes())
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<RepoPath, A::Error> {
                let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
                while let Some(b) = seq.next_element::<u8>()? {
                    bytes.push(b);
                }
                RepoPath::from_bytes(bytes).map_err(de::Error::custom)
            }
        }
        d.deserialize_bytes(V)
    }
}

fn invalid(bytes: &[u8], why: &str) -> AtlasError {
    AtlasError::Invalid(format!(
        "repository path {:?} {why}",
        String::from_utf8_lossy(bytes)
    ))
}

fn validate(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    if bytes.contains(&0) {
        return Err(invalid(bytes, "contains a NUL byte"));
    }
    if bytes[0] == b'/' {
        return Err(invalid(bytes, "is absolute"));
    }
    for seg in bytes.split(|b| *b == b'/') {
        match seg {
            b"" => return Err(invalid(bytes, "has an empty segment")),
            b"." | b".." => return Err(invalid(bytes, "has a '.' or '..' segment")),
            _ => {}
        }
    }
    Ok(())
}

/// The bytes of an OS path, as compared by Atlas: the raw bytes on Unix;
/// WTF-8 built from the UTF-16 units on Windows, with `\` turned into `/`;
/// UTF-8 (lossy) elsewhere.
#[cfg(unix)]
pub fn os_path_bytes(p: &Path) -> Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt;
    Cow::Borrowed(p.as_os_str().as_bytes())
}

/// See the Unix version. Built from `encode_wide`, not from
/// `as_encoded_bytes`, whose encoding the standard library leaves
/// unspecified: ids must not change with the toolchain.
#[cfg(windows)]
pub fn os_path_bytes(p: &Path) -> Cow<'_, [u8]> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = p.as_os_str().encode_wide().collect();
    Cow::Owned(wide_to_wtf8(&wide))
}

/// See the Unix version.
#[cfg(not(any(unix, windows)))]
pub fn os_path_bytes(p: &Path) -> Cow<'_, [u8]> {
    match p.to_string_lossy() {
        Cow::Borrowed(s) => Cow::Borrowed(s.as_bytes()),
        Cow::Owned(s) => Cow::Owned(s.into_bytes()),
    }
}

/// Encodes UTF-16 units as WTF-8 (a lone surrogate takes the 3-byte form),
/// `\` becoming `/`. The inverse of [`wtf8_to_wide`].
#[cfg(any(windows, test))]
fn wide_to_wtf8(wide: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(wide.len());
    for r in char::decode_utf16(wide.iter().copied()) {
        let cp = match r {
            Ok('\\') => u32::from('/'),
            Ok(c) => u32::from(c),
            Err(e) => u32::from(e.unpaired_surrogate()),
        };
        match cp {
            0..=0x7f => out.push(cp as u8),
            0x80..=0x7ff => out.extend([0xc0 | (cp >> 6) as u8, 0x80 | (cp & 0x3f) as u8]),
            0x800..=0xffff => out.extend([
                0xe0 | (cp >> 12) as u8,
                0x80 | ((cp >> 6) & 0x3f) as u8,
                0x80 | (cp & 0x3f) as u8,
            ]),
            _ => out.extend([
                0xf0 | (cp >> 18) as u8,
                0x80 | ((cp >> 12) & 0x3f) as u8,
                0x80 | ((cp >> 6) & 0x3f) as u8,
                0x80 | (cp & 0x3f) as u8,
            ]),
        }
    }
    out
}

#[cfg(unix)]
fn os_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(windows)]
fn os_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_wide(&wtf8_to_wide(bytes)))
}

#[cfg(not(any(unix, windows)))]
fn os_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// Decodes WTF-8 (UTF-8 that may also encode lone surrogates) to UTF-16
/// units, `/` becoming `\`. Bytes that are not WTF-8 become U+FFFD.
#[cfg(any(windows, test))]
fn wtf8_to_wide(bytes: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        let (len, init, min) = match b0 {
            0x00..=0x7f => (1, u32::from(b0), 0),
            0xc2..=0xdf => (2, u32::from(b0 & 0x1f), 0x80),
            0xe0..=0xef => (3, u32::from(b0 & 0x0f), 0x800),
            0xf0..=0xf4 => (4, u32::from(b0 & 0x07), 0x1_0000),
            _ => (0, 0, 0),
        };
        let mut cp = init;
        let mut ok = len > 0 && i + len <= bytes.len();
        if ok {
            for &b in &bytes[i + 1..i + len] {
                if b & 0xc0 != 0x80 {
                    ok = false;
                    break;
                }
                cp = (cp << 6) | u32::from(b & 0x3f);
            }
        }
        if !ok || cp < min || cp > 0x10_ffff {
            out.push(0xfffd);
            i += 1;
            continue;
        }
        i += len;
        if cp == u32::from(b'/') {
            out.push(u16::from(b'\\'));
        } else if let Ok(unit) = u16::try_from(cp) {
            out.push(unit);
        } else {
            let c = cp - 0x1_0000;
            out.push(0xd800 | (c >> 10) as u16);
            out.push(0xdc00 | (c & 0x3ff) as u16);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> RepoPath {
        RepoPath::try_from(s).unwrap()
    }

    #[test]
    fn accepts_and_rejects() {
        for ok in [
            "",
            "a",
            "a/b.rs",
            ".git",
            "a/.hidden/..x",
            "dir/sp ace",
            "a\\b",
        ] {
            assert!(RepoPath::try_from(ok).is_ok(), "{ok:?}");
        }
        for bad in [
            "/a", "a/", "a//b", ".", "..", "a/../b", "./a", "a/.", "a\0b", "/",
        ] {
            assert!(RepoPath::try_from(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn from_rel_os_rejects_absolute_and_dotdot() {
        assert!(RepoPath::from_rel_os(Path::new("/etc/passwd")).is_err());
        assert!(RepoPath::from_rel_os(Path::new("../x")).is_err());
        assert!(RepoPath::from_rel_os(Path::new("a/./b")).is_err());
        assert_eq!(
            RepoPath::from_rel_os(Path::new("src/lib.rs")).unwrap(),
            p("src/lib.rs")
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_unix_name_round_trips() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let raw: &[u8] = b"dir/caf\xe9.rs";
        let rp = RepoPath::from_rel_os(Path::new(OsStr::from_bytes(raw))).unwrap();
        assert_eq!(rp.as_bytes(), raw);
        let os = rp.to_os(Path::new("/repo"));
        assert_eq!(os.as_os_str().as_bytes(), b"/repo/dir/caf\xe9.rs");
        let back = RepoPath::from_rel_os(os.strip_prefix("/repo").unwrap()).unwrap();
        assert_eq!(back, rp);
        assert_eq!(rp.display().to_string(), "dir/caf\u{fffd}.rs");
        // JSON keeps the bytes, as a byte array since they are not UTF-8.
        let j = serde_json::to_string(&rp).unwrap();
        assert!(j.starts_with('['), "{j}");
        assert_eq!(serde_json::from_str::<RepoPath>(&j).unwrap(), rp);
    }

    #[test]
    fn orders_by_bytes() {
        let mut v = [
            p("b"),
            p("a/z"),
            p("B"),
            p("a"),
            p("a-b"),
            p("\u{e9}"),
            p("a/b"),
        ];
        v.sort();
        let got: Vec<String> = v.iter().map(|x| x.display().to_string()).collect();
        // '-' (0x2d) sorts before '/' (0x2f); upper case before lower case.
        assert_eq!(got, ["B", "a", "a-b", "a/b", "a/z", "b", "\u{e9}"]);
        assert!(p("Readme") != p("README"));
    }

    #[test]
    fn parent_name_components_join() {
        let x = p("a/b/c.rs");
        assert_eq!(x.parent(), Some(p("a/b")));
        assert_eq!(p("a").parent(), Some(RepoPath::root()));
        assert_eq!(RepoPath::root().parent(), None);
        assert_eq!(x.file_name(), Some(&b"c.rs"[..]));
        assert_eq!(RepoPath::root().file_name(), None);
        assert_eq!(
            x.components().collect::<Vec<_>>(),
            [&b"a"[..], b"b", b"c.rs"]
        );
        assert_eq!(RepoPath::root().components().count(), 0);
        assert_eq!(RepoPath::root().join(b"a").unwrap(), p("a"));
        assert_eq!(p("a/b").join(b"c.rs").unwrap(), x);
        assert!(p("a").join(b"..").is_err());
        assert!(p("a").join(b"b/c").is_err());
        assert!(p("a").join(b"").is_err());
        assert!(RepoPath::root().join(b"").is_err());
        assert!(x.starts_with(&p("a/b")));
        assert!(x.starts_with(&x));
        assert!(x.starts_with(&RepoPath::root()));
        assert!(!p("ab/c").starts_with(&p("a")));
    }

    #[test]
    fn to_os_joins_below_root() {
        let root = Path::new("repo");
        assert_eq!(RepoPath::root().to_os(root), PathBuf::from("repo"));
        assert_eq!(
            p("a/b.rs").to_os(root),
            Path::new("repo").join("a").join("b.rs")
        );
    }

    #[test]
    fn serde_forms() {
        use serde_test::{Configure, Token, assert_de_tokens, assert_tokens};
        let x = p("a/\u{e9}");
        assert_tokens(&x.clone().readable(), &[Token::Str("a/\u{e9}")]);
        assert_tokens(&x.clone().compact(), &[Token::Bytes("a/\u{e9}".as_bytes())]);
        let raw = RepoPath::from_bytes(&b"a/\xff"[..]).unwrap();
        assert_tokens(&raw.clone().readable(), &[Token::Bytes(b"a/\xff")]);
        assert_de_tokens(
            &raw.readable(),
            &[
                Token::Seq { len: Some(3) },
                Token::U8(b'a'),
                Token::U8(b'/'),
                Token::U8(0xff),
                Token::SeqEnd,
            ],
        );
        // Non-UTF-8 through JSON, on every platform.
        let j = serde_json::to_string(&RepoPath::from_bytes(&b"a/\xff"[..]).unwrap()).unwrap();
        assert_eq!(j, "[97,47,255]");
        assert_eq!(
            serde_json::from_str::<RepoPath>(&j).unwrap().as_bytes(),
            b"a/\xff"
        );
    }

    #[test]
    fn serde_round_trip_and_validation() {
        let x = p("src/main.rs");
        let j = serde_json::to_string(&x).unwrap();
        assert_eq!(j, "\"src/main.rs\"");
        assert_eq!(serde_json::from_str::<RepoPath>(&j).unwrap(), x);
        assert_eq!(
            serde_json::from_str::<RepoPath>("\"src/main.rs\"").unwrap(),
            x
        );
        assert!(serde_json::from_str::<RepoPath>("\"../x\"").is_err());
        assert!(serde_json::from_str::<RepoPath>("[47,97]").is_err());
    }

    #[test]
    fn wide_to_wtf8_encoding_and_round_trip() {
        let e = |s: &[u16]| wide_to_wtf8(s);
        assert_eq!(e(&[0x61, 0x5c, 0x62]), b"a/b");
        assert_eq!(e(&[0xe9]), "\u{e9}".as_bytes());
        assert_eq!(e(&[0xd83d, 0xde00]), "\u{1f600}".as_bytes());
        assert_eq!(e(&[0xd800]), b"\xed\xa0\x80");
        for wide in [
            &[0x61u16, 0xe9, 0x65e5][..],
            &[0xd83d, 0xde00, 0xdc00, 0x41],
        ] {
            assert_eq!(wtf8_to_wide(&wide_to_wtf8(wide)), wide);
        }
    }

    #[test]
    fn wtf8_decoding() {
        let w = |s: &[u8]| wtf8_to_wide(s);
        assert_eq!(
            w(b"a/b"),
            [u16::from(b'a'), u16::from(b'\\'), u16::from(b'b')]
        );
        assert_eq!(w("é".as_bytes()), [0xe9]);
        assert_eq!(w("😀".as_bytes()), [0xd83d, 0xde00]);
        // A lone surrogate, as Windows can hold in a file name.
        assert_eq!(w(b"\xed\xa0\x80"), [0xd800]);
        // Not WTF-8: an overlong form and a stray continuation byte.
        assert_eq!(w(b"\xc0\x80"), [0xfffd, 0xfffd]);
        assert_eq!(w(b"\x80a"), [0xfffd, u16::from(b'a')]);
        assert_eq!(w(b"\xe2\x82"), [0xfffd, 0xfffd]);
    }
}
