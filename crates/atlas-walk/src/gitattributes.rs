//! A small `.gitattributes` reader (story #67). Written from git's
//! documentation of the file format; it keeps only `linguist-generated` and
//! `linguist-vendored`.
//!
//! A line is `pattern attr...`. The pattern is gitignore-like but never
//! negated: without a `/` it matches a name at any depth below the file's
//! folder; with one it is anchored to that folder, and `*` does not cross a
//! `/`. A later line beats an earlier one, and a deeper file beats a shallower
//! one, for each attribute on its own. `attr` and `attr=true` set it, `-attr`
//! and `attr=false` clear it, and `!attr` goes back to unspecified.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// The largest `.gitattributes` read.
pub const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    /// `linguist-generated`: `Some(false)` is an explicit off.
    pub generated: Option<bool>,
    /// `linguist-vendored`.
    pub vendored: Option<bool>,
}

type Setting = Option<Option<bool>>; // None: not mentioned; Some(x): set to x

#[derive(Debug)]
struct Line {
    generated: Setting,
    vendored: Setting,
}

/// The lines of one `.gitattributes` file that matter.
#[derive(Debug, Default)]
pub struct AttrFile {
    set: GlobSet,
    lines: Vec<Line>,
}

fn setting(tok: &str, name: &str) -> Setting {
    if tok == name {
        return Some(Some(true));
    }
    if tok.strip_prefix('-') == Some(name) {
        return Some(Some(false));
    }
    if tok.strip_prefix('!') == Some(name) {
        return Some(None);
    }
    let v = tok.strip_prefix(name)?.strip_prefix('=')?;
    Some(Some(!matches!(v, "false" | "0")))
}

/// Split a line into its pattern and the rest. The pattern may be quoted.
fn split_pattern(line: &str) -> Option<(String, &str)> {
    if let Some(q) = line.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = q.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, &q[i + 1..])),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    other => out.push(other),
                },
                c => out.push(c),
            }
        }
        return None;
    }
    let end = line.find([' ', '\t']).unwrap_or(line.len());
    Some((line[..end].to_string(), &line[end..]))
}

fn glob_for(pattern: &str) -> Option<globset::Glob> {
    if pattern.is_empty() || pattern.starts_with('!') || pattern.ends_with('/') {
        return None; // not valid in gitattributes
    }
    let anchored = pattern.contains('/');
    let body = pattern.strip_prefix('/').unwrap_or(pattern);
    let text = if anchored {
        body.to_string()
    } else {
        format!("**/{body}")
    };
    GlobBuilder::new(&text)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
        .ok()
}

impl AttrFile {
    /// Parse the text of a `.gitattributes` file. Bad lines are skipped.
    pub fn parse(text: &str) -> AttrFile {
        let mut b = GlobSetBuilder::new();
        let mut lines = Vec::new();
        for raw in text.lines() {
            let line = raw.trim_matches(|c: char| c.is_whitespace());
            if line.is_empty() || line.starts_with('#') || line.starts_with("[attr]") {
                continue;
            }
            let Some((pat, rest)) = split_pattern(line) else {
                continue;
            };
            let (mut generated, mut vendored): (Setting, Setting) = (None, None);
            for tok in rest.split_whitespace() {
                generated = setting(tok, "linguist-generated").or(generated);
                vendored = setting(tok, "linguist-vendored").or(vendored);
            }
            if generated.is_none() && vendored.is_none() {
                continue;
            }
            let Some(glob) = glob_for(&pat) else { continue };
            b.add(glob);
            lines.push(Line {
                generated,
                vendored,
            });
        }
        let set = b.build().unwrap_or_default();
        AttrFile { set, lines }
    }

    /// Apply the lines that match `rel` (relative to this file's folder) on
    /// top of `attrs`, later lines last.
    fn apply(&self, rel: &Path, attrs: &mut Attrs) {
        if self.lines.is_empty() {
            return;
        }
        let mut hits = self.set.matches(rel);
        hits.sort_unstable();
        for i in hits {
            let l = &self.lines[i];
            if let Some(v) = l.generated {
                attrs.generated = v;
            }
            if let Some(v) = l.vendored {
                attrs.vendored = v;
            }
        }
    }
}

/// Every `.gitattributes` of a repository, by folder (relative to the root,
/// empty for the root itself).
#[derive(Debug, Default)]
pub struct GitAttributes {
    by_dir: HashMap<PathBuf, AttrFile>,
}

impl GitAttributes {
    pub fn is_empty(&self) -> bool {
        self.by_dir.is_empty()
    }

    pub fn insert(&mut self, dir: PathBuf, file: AttrFile) {
        self.by_dir.insert(dir, file);
    }

    /// The attributes of `rel`: the root file first, then each folder down to
    /// the file's own, so deeper files win.
    pub fn lookup(&self, rel: &Path) -> Attrs {
        let mut attrs = Attrs::default();
        if self.by_dir.is_empty() {
            return attrs;
        }
        let mut dirs: Vec<&Path> = rel.ancestors().skip(1).collect();
        dirs.reverse(); // "", "a", "a/b"
        for d in dirs {
            if let Some(f) = self.by_dir.get(d) {
                let sub = rel.strip_prefix(d).unwrap_or(rel);
                f.apply(sub, &mut attrs);
            }
        }
        attrs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(files: &[(&str, &str)], path: &str) -> Attrs {
        let mut g = GitAttributes::default();
        for (dir, text) in files {
            g.insert(PathBuf::from(dir), AttrFile::parse(text));
        }
        g.lookup(Path::new(path))
    }

    #[test]
    fn set_unset_value_and_reset() {
        let t = "a.c linguist-generated\nb.c -linguist-generated\nc.c linguist-generated=true\n\
                 d.c linguist-generated=false\ne.c linguist-vendored linguist-generated=false\n";
        let at = |p| look(&[("", t)], p);
        assert_eq!(at("a.c").generated, Some(true));
        assert_eq!(at("b.c").generated, Some(false));
        assert_eq!(at("c.c").generated, Some(true));
        assert_eq!(at("d.c").generated, Some(false));
        assert_eq!(at("e.c").vendored, Some(true));
        assert_eq!(at("e.c").generated, Some(false));
        assert_eq!(at("z.c"), Attrs::default());
        let t = "*.c linguist-generated\nkeep.c !linguist-generated\n";
        assert_eq!(look(&[("", t)], "keep.c").generated, None);
        assert_eq!(look(&[("", t)], "other.c").generated, Some(true));
    }

    #[test]
    fn later_lines_and_deeper_files_win() {
        let t = "*.c linguist-generated\nx.c -linguist-generated\n";
        assert_eq!(look(&[("", t)], "x.c").generated, Some(false));
        assert_eq!(look(&[("", t)], "y.c").generated, Some(true));
        let root = "*.c linguist-generated\n";
        let sub = "keep.c -linguist-generated\n";
        let files = [("", root), ("src", sub)];
        assert_eq!(look(&files, "src/keep.c").generated, Some(false));
        assert_eq!(look(&files, "src/deep/keep.c").generated, Some(false));
        assert_eq!(look(&files, "keep.c").generated, Some(true));
        assert_eq!(look(&files, "other/keep.c").generated, Some(true));
    }

    #[test]
    fn patterns() {
        let t = "gen/** linguist-generated\n/top.c linguist-vendored\nsub/*.h linguist-vendored\n";
        let at = |p| look(&[("", t)], p);
        assert_eq!(at("gen/a/b.c").generated, Some(true));
        assert_eq!(at("x/gen/a.c").generated, None);
        assert_eq!(at("top.c").vendored, Some(true));
        assert_eq!(at("a/top.c").vendored, None);
        assert_eq!(at("sub/a.h").vendored, Some(true));
        assert_eq!(at("sub/d/a.h").vendored, None);
        // A name without a slash matches at any depth below the file.
        let t = "*.pb.go linguist-generated\n";
        assert_eq!(look(&[("", t)], "a/b/x.pb.go").generated, Some(true));
        assert_eq!(look(&[("a", t)], "b/x.pb.go").generated, None);
        assert_eq!(look(&[("a", t)], "a/b/x.pb.go").generated, Some(true));
    }

    #[test]
    fn comments_quotes_crlf_and_noise() {
        let t = "# comment\r\n\r\n\"with space.c\" linguist-generated\r\n\
                 other.c text eol=lf linguist-vendored\r\n[attr]macro linguist-generated\n\
                 !neg.c linguist-generated\ndir/ linguist-generated\nplain.c text\n";
        let at = |p| look(&[("", t)], p);
        assert_eq!(at("with space.c").generated, Some(true));
        assert_eq!(at("other.c").vendored, Some(true));
        assert_eq!(at("neg.c").generated, None);
        assert_eq!(at("dir/a.c").generated, None);
        assert_eq!(at("plain.c"), Attrs::default());
    }
}
