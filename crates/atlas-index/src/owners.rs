//! CODEOWNERS and team mapping for the Owners lens (SDD 9, story #427).
//!
//! Pure functions: [`Codeowners::parse`] reads the text of a CODEOWNERS file,
//! [`Codeowners::owner_of`] gives the owners of a path (the last matching
//! pattern wins), and [`TeamMap`] maps owner handles to team names from the
//! `[teams]` table of `atlas.toml`. Owner handles and e-mail addresses are
//! personal data: they are kept only as the label stored in the local cache.
//!
//! Pattern rules follow the GitHub documentation: no negation, no `[...]`
//! classes; `*` stays inside one folder name, `**` crosses folders; a
//! pattern with no slash (other than a trailing one) matches at any depth;
//! a leading slash anchors at the root; a trailing slash matches a folder and
//! everything below it; `docs/*` matches files directly in `docs` only.

use std::collections::BTreeMap;
use std::path::Path;

/// Where a CODEOWNERS file is looked for, first hit wins (GitHub order).
pub const CODEOWNERS_PLACES: [&str; 4] = [
    ".github/CODEOWNERS",
    "CODEOWNERS",
    "docs/CODEOWNERS",
    ".gitlab/CODEOWNERS",
];

/// Largest CODEOWNERS file that is read (GitHub ignores files over 3 MB).
pub const MAX_CODEOWNERS_BYTES: u64 = 3 * 1024 * 1024;

/// Read the first CODEOWNERS file found under `root`, never through a symlink.
pub fn load_codeowners(root: &Path) -> Option<Codeowners> {
    use std::io::Read;
    for place in CODEOWNERS_PLACES {
        let path = root.join(place);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_CODEOWNERS_BYTES {
            continue;
        }
        let mut buf = Vec::new();
        if std::fs::File::open(&path)
            .and_then(|f| f.take(MAX_CODEOWNERS_BYTES + 1).read_to_end(&mut buf))
            .is_err()
        {
            continue;
        }
        return Some(Codeowners::parse(&String::from_utf8_lossy(&buf)));
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    segs: Vec<String>,
    /// Pattern ended in `/`: matches folders only, so needs a path below.
    dir_only: bool,
    /// Whether a match may be a folder holding the rest of the path.
    covers_below: bool,
    owners: Vec<String>,
}

/// The parsed rules of one CODEOWNERS file, in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Codeowners {
    rules: Vec<Rule>,
}

impl Codeowners {
    /// Parse the text of a CODEOWNERS file. A line that cannot be read is
    /// skipped. Section headers (`[Section]`) are skipped, their rules count.
    pub fn parse(text: &str) -> Codeowners {
        let mut rules = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') || line.starts_with("^[") {
                continue;
            }
            let mut toks = line.split_whitespace();
            let Some(pat) = toks.next() else { continue };
            let mut owners = Vec::new();
            for t in toks {
                if t.starts_with('#') {
                    break;
                }
                owners.push(t.to_string());
            }
            if let Some(rule) = compile(pat, owners) {
                rules.push(rule);
            }
        }
        Codeowners { rules }
    }

    /// Number of rules.
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Owners of `path` (relative, `/` separated) from the last matching
    /// rule. `None` when no rule matches or the last match names nobody.
    pub fn owner_of(&self, path: &str) -> Option<&[String]> {
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.is_empty() {
            return None;
        }
        let rule = self.rules.iter().rev().find(|r| rule_matches(r, &segs))?;
        if rule.owners.is_empty() {
            None
        } else {
            Some(&rule.owners)
        }
    }

    /// The owner label stored for `path`: owners joined by one space.
    pub fn label_of(&self, path: &str) -> Option<String> {
        self.owner_of(path).map(|o| o.join(" "))
    }
}

fn compile(pat: &str, owners: Vec<String>) -> Option<Rule> {
    let pat = pat
        .strip_prefix('\\')
        .filter(|r| r.starts_with('#'))
        .unwrap_or(pat);
    let dir_only = pat.ends_with('/');
    let core = pat.trim_end_matches('/');
    let anchored = core.starts_with('/') || core.trim_start_matches('/').contains('/');
    let core = core.trim_start_matches('/');
    if core.is_empty() {
        return None;
    }
    let mut segs: Vec<String> = Vec::new();
    if !anchored {
        segs.push("**".to_string());
    }
    segs.extend(core.split('/').filter(|s| !s.is_empty()).map(String::from));
    let last = segs.last()?.clone();
    let covers_below = dir_only || last == "**" || !last.contains(['*', '?']);
    Some(Rule {
        segs,
        dir_only,
        covers_below,
        owners,
    })
}

fn rule_matches(r: &Rule, path: &[&str]) -> bool {
    // Try every length of path prefix the pattern could end on.
    for end in 1..=path.len() {
        let below = end < path.len();
        if below && !r.covers_below {
            continue;
        }
        if !below && r.dir_only {
            continue;
        }
        if match_segs(&r.segs, &path[..end]) {
            return true;
        }
    }
    false
}

fn match_segs(pat: &[String], path: &[&str]) -> bool {
    match pat.split_first() {
        None => path.is_empty(),
        // A final `**` stands for something inside the folder, so it needs
        // at least one segment.
        Some((p, rest)) if p == "**" && rest.is_empty() => !path.is_empty(),
        Some((p, rest)) if p == "**" => {
            (0..=path.len()).any(|skip| match_segs(rest, &path[skip..]))
        }
        Some((p, rest)) => match path.split_first() {
            Some((s, tail)) => glob(p.as_bytes(), s.as_bytes()) && match_segs(rest, tail),
            None => false,
        },
    }
}

/// `*` any run of characters, `?` one character; everything else literal.
fn glob(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == s[si]) && p[pi] != b'*' {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == b'*')
}

/// People to teams, from `[teams]` in `atlas.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamMap {
    /// Lower-cased member to team name; the first team in name order wins.
    by_member: BTreeMap<String, String>,
}

impl TeamMap {
    pub fn new(teams: &BTreeMap<String, Vec<String>>) -> TeamMap {
        let mut by_member = BTreeMap::new();
        for (team, members) in teams {
            for m in members {
                by_member
                    .entry(m.trim().to_lowercase())
                    .or_insert_with(|| team.clone());
            }
        }
        TeamMap { by_member }
    }

    pub fn is_empty(&self) -> bool {
        self.by_member.is_empty()
    }

    /// The team of a person (handle, name or e-mail address), if listed.
    pub fn team_of(&self, member: &str) -> Option<&str> {
        self.by_member
            .get(&member.trim().to_lowercase())
            .map(String::as_str)
    }

    /// Map each owner of a stored label to its team when it has one, drop
    /// repeats, keep order, and join with one space.
    pub fn apply(&self, label: &str) -> String {
        let mut out: Vec<&str> = Vec::new();
        for o in label.split_whitespace() {
            let name = self.team_of(o).unwrap_or(o);
            if !out.contains(&name) {
                out.push(name);
            }
        }
        out.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(co: &Codeowners, p: &str) -> Option<String> {
        co.label_of(p)
    }

    #[test]
    fn last_match_wins_and_comments_are_skipped() {
        let co = Codeowners::parse(
            "# top\n* @org/everyone\n*.rs @org/rust # trailing\n/src/gen/ @org/gen\n",
        );
        assert_eq!(owner(&co, "README.md").as_deref(), Some("@org/everyone"));
        assert_eq!(owner(&co, "src/a/b.rs").as_deref(), Some("@org/rust"));
        assert_eq!(owner(&co, "src/gen/x.rs").as_deref(), Some("@org/gen"));
    }

    #[test]
    fn anchoring_and_depth() {
        let co =
            Codeowners::parse("/build/logs/ @a\ndocs/* @b\napps/ @c\n/top.txt @d\nnote.md @e\n");
        assert_eq!(owner(&co, "build/logs/x/y.log").as_deref(), Some("@a"));
        assert_eq!(owner(&co, "other/build/logs/x.log"), None);
        assert_eq!(owner(&co, "docs/a.md").as_deref(), Some("@b"));
        assert_eq!(owner(&co, "docs/sub/a.md"), None);
        assert_eq!(owner(&co, "x/apps/y/z.rs").as_deref(), Some("@c"));
        assert_eq!(owner(&co, "top.txt").as_deref(), Some("@d"));
        assert_eq!(owner(&co, "sub/top.txt"), None);
        assert_eq!(owner(&co, "a/b/note.md").as_deref(), Some("@e"));
    }

    #[test]
    fn double_star_and_wildcards() {
        let co = Codeowners::parse("/a/**/z.txt @a\n/docs/** @b\n/src/f?o*.rs @c\n");
        assert_eq!(owner(&co, "a/z.txt").as_deref(), Some("@a"));
        assert_eq!(owner(&co, "a/b/c/z.txt").as_deref(), Some("@a"));
        assert_eq!(owner(&co, "docs/x/y.md").as_deref(), Some("@b"));
        assert_eq!(owner(&co, "docs"), None);
        assert_eq!(owner(&co, "src/fxoabc.rs").as_deref(), Some("@c"));
        assert_eq!(owner(&co, "src/sub/fxo.rs"), None);
    }

    #[test]
    fn pattern_without_owners_clears_ownership() {
        let co = Codeowners::parse("* @a\n/vendor/\n");
        assert_eq!(owner(&co, "vendor/x.c"), None);
        assert_eq!(owner(&co, "lib.c").as_deref(), Some("@a"));
    }

    #[test]
    fn several_owners_and_email_owner() {
        let co = Codeowners::parse("*.md @org/docs author.a@example.invalid\n");
        assert_eq!(
            owner(&co, "a.md").as_deref(),
            Some("@org/docs author.a@example.invalid")
        );
    }

    #[test]
    fn sections_and_escaped_hash() {
        let co = Codeowners::parse("[Docs]\n\\#hash.txt @a\n");
        assert_eq!(owner(&co, "#hash.txt").as_deref(), Some("@a"));
        assert_eq!(co.len(), 1);
    }

    #[test]
    fn teams_map_people_and_dedupe() {
        let mut t = BTreeMap::new();
        t.insert(
            "platform".to_string(),
            vec!["@person-a".to_string(), "@Person-B".to_string()],
        );
        let m = TeamMap::new(&t);
        assert_eq!(m.apply("@person-a @person-b @other"), "platform @other");
        assert_eq!(m.team_of("@PERSON-A"), Some("platform"));
        assert!(TeamMap::default().is_empty());
    }

    #[test]
    fn load_prefers_github_folder() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".github")).unwrap();
        std::fs::write(d.path().join(".github/CODEOWNERS"), "* @in-github\n").unwrap();
        std::fs::write(d.path().join("CODEOWNERS"), "* @in-root\n").unwrap();
        let co = load_codeowners(d.path()).unwrap();
        assert_eq!(co.label_of("x").as_deref(), Some("@in-github"));
        assert!(load_codeowners(tempfile::tempdir().unwrap().path()).is_none());
    }
}
