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
    read_codeowners(root).map(|(_, text)| Codeowners::parse(&text))
}

/// The place and text of the first CODEOWNERS file found under `root`.
fn read_codeowners(root: &Path) -> Option<(&'static str, String)> {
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
        return Some((
            place,
            String::from_utf8_lossy(&buf)
                .trim_start_matches('\u{feff}')
                .to_string(),
        ));
    }
    None
}

/// Fingerprint of everything the owner labels are computed from: the
/// CODEOWNERS file in use and the `[teams]` table. When it differs from the
/// last one, recompute the labels. Nothing is stored in the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnersFingerprint([u8; 32]);

/// Read the inputs of the owner labels under `root` and fingerprint them.
pub fn owners_fingerprint(root: &Path, teams: &BTreeMap<String, Vec<String>>) -> OwnersFingerprint {
    let mut h = blake3::Hasher::new();
    match read_codeowners(root) {
        Some((place, text)) => {
            h.update(b"codeowners\0");
            h.update(place.as_bytes());
            h.update(&[0]);
            h.update(text.as_bytes());
        }
        None => {
            h.update(b"none\0");
        }
    }
    // BTreeMap order is stable, so the bytes are too.
    for (team, members) in teams {
        h.update(b"\0team\0");
        h.update(team.as_bytes());
        for m in members {
            h.update(&[0]);
            h.update(m.as_bytes());
        }
    }
    OwnersFingerprint(*h.finalize().as_bytes())
}

/// Owner labels for a list of paths: `label_of[i]` indexes `labels`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnerLabels {
    /// Distinct labels, in order of first use.
    pub labels: Vec<String>,
    /// One entry per input path; `None` when nobody owns it.
    pub label_of: Vec<Option<u32>>,
}

impl OwnerLabels {
    pub fn get(&self, i: usize) -> Option<&str> {
        let l = (*self.label_of.get(i)?)?;
        self.labels.get(l as usize).map(String::as_str)
    }
}

impl Codeowners {
    /// Labels for every path in one call, in parallel, with `[teams]`
    /// applied on top. Output order follows `paths`; the result does not
    /// depend on the thread count.
    pub fn label_all<S: AsRef<str> + Sync>(&self, paths: &[S], teams: &TeamMap) -> OwnerLabels {
        use rayon::prelude::*;
        // Rules with the same owner list share one id, so the team mapping
        // runs once per distinct owner list and not once per path.
        let mut table: Vec<String> = Vec::new();
        let mut ids: BTreeMap<String, u32> = BTreeMap::new();
        let rule_label: Vec<Option<u32>> = self
            .rules
            .iter()
            .map(|r| {
                if r.owners.is_empty() {
                    return None;
                }
                let raw = r.owners.join(" ");
                let mapped = if teams.is_empty() {
                    raw
                } else {
                    teams.apply(&raw)
                };
                Some(*ids.entry(mapped.clone()).or_insert_with(|| {
                    table.push(mapped);
                    (table.len() - 1) as u32
                }))
            })
            .collect();
        let hit: Vec<Option<usize>> = paths
            .par_iter()
            .map(|p| self.last_match(p.as_ref()))
            .collect();
        // Renumber in order of first use so the output is deterministic.
        let mut remap: Vec<Option<u32>> = vec![None; table.len()];
        let mut labels = Vec::new();
        let label_of = hit
            .into_iter()
            .map(|h| {
                let id = rule_label[h?]? as usize;
                Some(*remap[id].get_or_insert_with(|| {
                    labels.push(table[id].clone());
                    (labels.len() - 1) as u32
                }))
            })
            .collect();
        OwnerLabels { labels, label_of }
    }

    fn last_match(&self, path: &str) -> Option<usize> {
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.is_empty() {
            return None;
        }
        self.rules.iter().rposition(|r| rule_matches(r, &segs))
    }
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
        let rule = &self.rules[self.last_match(path)?];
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
    for seg in core.split('/').filter(|s| !s.is_empty()) {
        // A run of `**` means the same as one.
        if seg == "**" && segs.last().is_some_and(|l| l == "**") {
            continue;
        }
        segs.push(seg.to_string());
    }
    let last = segs.last()?.clone();
    let covers_below = dir_only || last == "**" || !anchored || !last.contains(['*', '?']);
    Some(Rule {
        segs,
        dir_only,
        covers_below,
        owners,
    })
}

fn rule_matches(r: &Rule, path: &[&str]) -> bool {
    // An anchored pattern must match the first folder name; most rules end
    // here, which keeps a few hundred rules cheap over a million paths.
    if r.segs[0] != "**" && !glob(r.segs[0].as_bytes(), path[0].as_bytes()) {
        return false;
    }
    // Fast path: a pattern with one name, at any depth.
    if r.segs.len() == 2 && r.segs[0] == "**" && r.segs[1] != "**" {
        let g = r.segs[1].as_bytes();
        let n = path.len();
        let last_ok = !r.dir_only && glob(g, path[n - 1].as_bytes());
        return last_ok || (r.covers_below && path[..n - 1].iter().any(|s| glob(g, s.as_bytes())));
    }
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
    // Positions in `path` reachable after each pattern segment; the work is
    // pattern length times path length whatever the pattern holds.
    let n = path.len();
    let mut cur = vec![false; n + 1];
    cur[0] = true;
    for (i, p) in pat.iter().enumerate() {
        if p == "**" {
            // A final `**` stands for something inside the folder, so it
            // needs at least one segment.
            if i + 1 == pat.len() {
                return cur[..n].iter().any(|&b| b);
            }
            if let Some(first) = cur.iter().position(|&b| b) {
                cur[first..].fill(true);
            }
        } else {
            let mut next = vec![false; n + 1];
            for k in 0..n {
                if cur[k] && glob(p.as_bytes(), path[k].as_bytes()) {
                    next[k + 1] = true;
                }
            }
            cur = next;
        }
        if !cur.iter().any(|&b| b) {
            return false;
        }
    }
    cur[n]
}

/// `*` any run of characters, `?` one character; everything else literal.
fn glob(p: &[u8], s: &[u8]) -> bool {
    if p.is_ascii() && s.is_ascii() {
        return glob_of(p, s, b'*', b'?');
    }
    let p: Vec<char> = String::from_utf8_lossy(p).chars().collect();
    let s: Vec<char> = String::from_utf8_lossy(s).chars().collect();
    glob_of(&p, &s, '*', '?')
}

fn glob_of<T: PartialEq + Copy>(p: &[T], s: &[T], any: T, one: T) -> bool {
    let (mut pi, mut si) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == one || p[pi] == s[si]) && p[pi] != any {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == any {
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
    p[pi..].iter().all(|&c| c == any)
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
                if m.trim().is_empty() {
                    continue;
                }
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
    fn many_double_stars_stay_fast() {
        let path = vec!["d"; 31].join("/");
        let shapes = [
            format!("{} @a", vec!["**"; 40].join("/") + "/x"),
            format!("/{} @a", vec!["**/a"; 20].join("/") + "/x"),
            format!("{} @a", vec!["**/a"; 20].join("/") + "/x"),
        ];
        let t = std::time::Instant::now();
        for r in &shapes {
            let co = Codeowners::parse(r);
            assert_eq!(co.owner_of(&path), None);
            let deep = vec!["a"; 60].join("/") + "/y";
            assert_eq!(co.owner_of(&deep), None);
            let hit = vec!["a"; 20].join("/") + "/x";
            let hit_owner = co.owner_of(&hit).map(|o| o.to_vec());
            if !r.starts_with('/') {
                assert_eq!(hit_owner, Some(vec!["@a".to_string()]), "{r}");
            }
        }
        assert!(t.elapsed().as_millis() < 5000, "{:?}", t.elapsed());
    }

    #[test]
    fn empty_team_member_maps_nothing() {
        let mut t = BTreeMap::new();
        t.insert(
            "core".to_string(),
            vec![
                "".to_string(),
                " ".to_string(),
                "a@example.invalid".to_string(),
            ],
        );
        let m = TeamMap::new(&t);
        assert_eq!(m.team_of(""), None);
        assert_eq!(m.team_of("a@example.invalid"), Some("core"));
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
    fn unanchored_wildcard_owns_folder_contents_and_question_mark_is_a_character() {
        let co = Codeowners::parse("legacy* @a\n/src/?.rs @b\n");
        assert_eq!(owner(&co, "legacy-v1/src/a.rs").as_deref(), Some("@a"));
        assert_eq!(owner(&co, "src/\u{e9}.rs").as_deref(), Some("@b"));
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
    fn label_all_matches_label_of_and_applies_teams() {
        let co = Codeowners::parse("* @a\n/src/ @b @c\n/gen/\n");
        let mut t = BTreeMap::new();
        t.insert("core".to_string(), vec!["@b".to_string(), "@c".to_string()]);
        let paths = ["x.md", "src/a.rs", "gen/z", "src/b/c.rs"];
        let plain = co.label_all(&paths, &TeamMap::default());
        for (i, p) in paths.iter().enumerate() {
            assert_eq!(plain.get(i).map(str::to_string), co.label_of(p));
        }
        let teamed = co.label_all(&paths, &TeamMap::new(&t));
        assert_eq!(teamed.get(1), Some("core"));
        assert_eq!(teamed.get(3), Some("core"));
        assert_eq!(teamed.get(2), None);
        assert_eq!(teamed.labels, ["@a", "core"]);
    }

    #[test]
    fn fingerprint_changes_with_either_input() {
        let d = tempfile::tempdir().unwrap();
        let none = BTreeMap::new();
        let f0 = owners_fingerprint(d.path(), &none);
        std::fs::write(d.path().join("CODEOWNERS"), "* @a\n").unwrap();
        let f1 = owners_fingerprint(d.path(), &none);
        assert_ne!(f0, f1);
        assert_eq!(f1, owners_fingerprint(d.path(), &none));
        std::fs::write(d.path().join("CODEOWNERS"), "* @b\n").unwrap();
        assert_ne!(f1, owners_fingerprint(d.path(), &none));
        let mut t = BTreeMap::new();
        t.insert("x".to_string(), vec!["@a".to_string()]);
        assert_ne!(
            owners_fingerprint(d.path(), &none),
            owners_fingerprint(d.path(), &t)
        );
    }

    #[test]
    #[ignore]
    fn time_one_million_paths() {
        use std::fmt::Write as _;
        let mut text = String::from("* @org/default\n");
        for i in 0..300 {
            let _ = match i % 4 {
                0 => writeln!(text, "/d{}/m{}/ @org/t{}", i % 50, i % 13, i % 17),
                1 => writeln!(text, "*.ext{} @org/t{}", i % 9, i % 17),
                2 => writeln!(text, "/d{}/**/gen{}.rs @org/t{}", i % 50, i % 7, i % 17),
                _ => writeln!(
                    text,
                    "m{}/ @org/t{} author.a@example.invalid",
                    i % 13,
                    i % 17
                ),
            };
        }
        let co = Codeowners::parse(&text);
        let paths: Vec<String> = (0..1_000_000u32)
            .map(|i| format!("d{}/m{}/s{}/f{}.ext{}", i % 50, i % 13, i % 101, i, i % 9))
            .collect();
        let t = std::time::Instant::now();
        let out = co.label_all(&paths, &TeamMap::default());
        let ms = t.elapsed().as_millis();
        let owned = out.label_of.iter().flatten().count();
        eprintln!(
            "label_all: {} rules, {} paths, {} owned, {} labels, {ms} ms, {} threads",
            co.len(),
            paths.len(),
            owned,
            out.labels.len(),
            rayon::current_num_threads()
        );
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
