//! `tsconfig.json` and `jsconfig.json`: `compilerOptions.baseUrl`,
//! `compilerOptions.paths` and `extends`, read from the manifest texts.
//!
//! A file is governed by the nearest `tsconfig.json` (else `jsconfig.json`)
//! at or above its folder. `extends` (a string or a list, later entries
//! overriding earlier ones) is followed when it names a file in the
//! repository by a relative path; a package name is not followed and is
//! counted. `baseUrl` is relative to the config that sets it; `paths`
//! targets are relative to the effective `baseUrl`, else to the config that
//! sets `paths`. A config that is not JSON even with comments and trailing
//! commas removed is skipped and counted, so the next one up governs.

use std::collections::HashMap;

use serde_json::Value;

use super::jsonc;
use super::specifier::{dir_of, join};
use crate::lang::Manifests;

/// One `paths` entry: `pattern` with at most one `*`, and its targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PathRule {
    prefix: String,
    /// `None` for a pattern with no `*` (an exact match).
    suffix: Option<String>,
    pub(crate) targets: Vec<String>,
}

impl PathRule {
    fn new(pattern: &str, targets: Vec<String>) -> Option<Self> {
        let (prefix, suffix) = match pattern.find('*') {
            Some(i) => {
                let suffix = &pattern[i + 1..];
                if suffix.contains('*') {
                    return None;
                }
                (pattern[..i].to_owned(), Some(suffix.to_owned()))
            }
            None => (pattern.to_owned(), None),
        };
        Some(PathRule {
            prefix,
            suffix,
            targets,
        })
    }

    /// The text `*` stands for when `spec` matches, `""` for an exact match.
    fn capture<'s>(&self, spec: &'s str) -> Option<&'s str> {
        match &self.suffix {
            None => (spec == self.prefix).then_some(""),
            Some(suf) => {
                let ok = spec.len() >= self.prefix.len() + suf.len()
                    && spec.starts_with(self.prefix.as_str())
                    && spec.ends_with(suf.as_str());
                ok.then(|| &spec[self.prefix.len()..spec.len() - suf.len()])
            }
        }
    }
}

/// The options that govern a file, after `extends`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Effective {
    /// The `baseUrl` folder as a repository path.
    pub(crate) base_url: Option<Vec<u8>>,
    /// The `paths` rules in the order written, and the folder of the config
    /// that set them.
    pub(crate) paths: Option<(Vec<PathRule>, Vec<u8>)>,
}

impl Effective {
    /// The folder `paths` targets are relative to.
    fn paths_base(&self) -> Option<&[u8]> {
        let (_, dir) = self.paths.as_ref()?;
        Some(self.base_url.as_deref().unwrap_or(dir))
    }

    /// The candidate paths for `spec` from the best `paths` rule, in order,
    /// as repository paths; `None` when no rule matches. TypeScript's
    /// choice: an exact pattern first, else the longest prefix; the first
    /// written among equals.
    /// The flag is true for a catch-all pattern (`*` alone or with a
    /// suffix only), which does not mark a specifier as an alias.
    pub(crate) fn path_candidates(&self, spec: &str) -> Option<(Vec<Vec<u8>>, bool)> {
        let (rules, _) = self.paths.as_ref()?;
        let base = self.paths_base()?;
        let mut best: Option<(&PathRule, &str)> = None;
        for r in rules {
            let Some(cap) = r.capture(spec) else { continue };
            let better = match best {
                None => true,
                Some((b, _)) => match (&b.suffix, &r.suffix) {
                    (None, _) => false,
                    (Some(_), None) => true,
                    (Some(_), Some(_)) => r.prefix.len() > b.prefix.len(),
                },
            };
            if better {
                best = Some((r, cap));
            }
        }
        let (rule, cap) = best?;
        let catch_all = rule.suffix.is_some() && rule.prefix.is_empty();
        Some((
            rule.targets
                .iter()
                .filter_map(|t| join(base, &t.replacen('*', cap, 1)))
                .collect(),
            catch_all,
        ))
    }
}

/// Counts of the configs read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConfigCounts {
    /// Config files read (governing or reached by `extends`).
    pub read: u64,
    /// Config files skipped: not JSON even after comments and trailing
    /// commas are removed.
    pub malformed: u64,
    /// `extends` entries followed to a file of the repository.
    pub extends_followed: u64,
    /// `extends` entries naming a package: not followed.
    pub extends_package: u64,
    /// `extends` entries naming a missing file, or closing a cycle.
    pub extends_missing: u64,
}

/// The governing configs by folder.
#[derive(Debug, Default)]
pub(crate) struct Configs {
    by_dir: HashMap<Vec<u8>, Effective>,
    pub(crate) counts: ConfigCounts,
}

struct Raw {
    extends: Vec<String>,
    base_url: Option<String>,
    paths: Option<Vec<(String, Vec<String>)>>,
}

fn raw(text: &str) -> Option<Raw> {
    let v = jsonc::parse(text)?;
    let obj = v.as_object()?;
    let extends = match obj.get("extends") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    let co = obj.get("compilerOptions").and_then(Value::as_object);
    let base_url = co
        .and_then(|c| c.get("baseUrl"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let paths = co.and_then(|c| c.get("paths")).and_then(Value::as_object);
    let paths = paths.map(|m| {
        m.iter()
            .map(|(k, v)| {
                let ts = match v {
                    Value::Array(a) => a
                        .iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect(),
                    Value::String(s) => vec![s.clone()],
                    _ => Vec::new(),
                };
                (k.clone(), ts)
            })
            .collect()
    });
    Some(Raw {
        extends,
        base_url,
        paths,
    })
}

/// Whether a manifest file name is a governing config name.
fn governing_name(name: &[u8]) -> Option<u8> {
    match name {
        b"tsconfig.json" => Some(0),
        b"jsconfig.json" => Some(1),
        _ => None,
    }
}

struct Builder<'m> {
    manifests: &'m Manifests,
    memo: HashMap<Vec<u8>, Option<Effective>>,
    stack: Vec<Vec<u8>>,
    counts: ConfigCounts,
    /// Configs already counted; a config computed again (after a cycle)
    /// is not counted twice.
    seen: std::collections::HashSet<Vec<u8>>,
    /// Nonzero while computing a config again: counts are left alone.
    quiet: u32,
    /// Cycles met so far.
    cycles: u64,
}

impl Builder<'_> {
    fn text(&self, path: &[u8]) -> Option<&str> {
        let p = atlas_core::RepoPath::from_bytes(path.to_vec()).ok()?;
        self.manifests.get(&p).map(String::as_str)
    }

    /// The file an `extends` entry of the config in `dir` names.
    fn extends_target(&mut self, dir: &[u8], e: &str) -> Option<Vec<u8>> {
        if !(e.starts_with("./") || e.starts_with("../")) {
            self.count(|c| c.extends_package += 1);
            return None;
        }
        let mut cands = Vec::new();
        if !e.ends_with(".json") {
            cands.push(format!("{e}.json"));
        }
        cands.push(e.to_owned());
        cands.push(format!("{}/tsconfig.json", e.trim_end_matches('/')));
        let found = cands
            .iter()
            .filter_map(|c| join(dir, c))
            .find(|p| self.text(p).is_some());
        if found.is_none() {
            self.count(|c| c.extends_missing += 1);
        }
        found
    }

    fn count(&mut self, f: impl FnOnce(&mut ConfigCounts)) {
        if self.quiet == 0 {
            f(&mut self.counts);
        }
    }

    fn effective(&mut self, path: &[u8]) -> Option<Effective> {
        if let Some(e) = self.memo.get(path) {
            return e.clone();
        }
        if self.stack.iter().any(|p| p == path) {
            self.cycles += 1;
            self.count(|c| c.extends_missing += 1);
            return None;
        }
        let again = !self.seen.insert(path.to_vec());
        if again {
            self.quiet += 1;
        }
        let e = self.compute(path);
        if again {
            self.quiet -= 1;
        }
        e
    }

    fn compute(&mut self, path: &[u8]) -> Option<Effective> {
        let cycles_before = self.cycles;
        let parsed = self.text(path).and_then(raw);
        let Some(r) = parsed else {
            self.count(|c| c.malformed += 1);
            self.memo.insert(path.to_vec(), None);
            return None;
        };
        self.count(|c| c.read += 1);
        self.stack.push(path.to_vec());
        let dir = dir_of(path).to_vec();
        let mut eff = Effective::default();
        for e in &r.extends {
            let Some(t) = self.extends_target(&dir, e) else {
                continue;
            };
            if let Some(p) = self.effective(&t) {
                self.count(|c| c.extends_followed += 1);
                if p.base_url.is_some() {
                    eff.base_url = p.base_url;
                }
                if p.paths.is_some() {
                    eff.paths = p.paths;
                }
            }
        }
        self.stack.pop();
        if let Some(b) = &r.base_url {
            eff.base_url = join(&dir, b);
        }
        if let Some(ps) = r.paths {
            let rules = ps
                .into_iter()
                .filter_map(|(k, ts)| PathRule::new(&k, ts))
                .collect();
            eff.paths = Some((rules, dir));
        }
        // A result that met a cycle while an outer config was still open
        // is partial: computed again when it is asked for on its own.
        if self.cycles == cycles_before || self.stack.is_empty() {
            self.memo.insert(path.to_vec(), Some(eff.clone()));
        }
        Some(eff)
    }
}

impl Configs {
    /// Read every governing config among `manifests`.
    pub(crate) fn build(manifests: &Manifests) -> Self {
        let mut b = Builder {
            manifests,
            memo: HashMap::new(),
            stack: Vec::new(),
            counts: ConfigCounts::default(),
            seen: Default::default(),
            quiet: 0,
            cycles: 0,
        };
        // (folder, rank, path), so `tsconfig.json` wins over `jsconfig.json`.
        let mut gov: Vec<(Vec<u8>, u8, Vec<u8>)> = manifests
            .keys()
            .filter_map(|p| {
                let rank = governing_name(p.file_name()?)?;
                Some((dir_of(p.as_bytes()).to_vec(), rank, p.as_bytes().to_vec()))
            })
            .collect();
        gov.sort();
        let mut by_dir = HashMap::new();
        for (dir, _, path) in gov {
            if by_dir.contains_key(&dir) {
                continue;
            }
            if let Some(e) = b.effective(&path) {
                by_dir.insert(dir, e);
            }
        }
        // Configs reached only through `extends` are counted too.
        Configs {
            by_dir,
            counts: b.counts,
        }
    }

    /// The config governing the file at `path`.
    pub(crate) fn governing(&self, path: &[u8]) -> Option<&Effective> {
        let mut dir = dir_of(path);
        loop {
            if let Some(e) = self.by_dir.get(dir) {
                return Some(e);
            }
            if dir.is_empty() {
                return None;
            }
            dir = dir_of(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::RepoPath;

    fn manifests(list: &[(&str, &str)]) -> Manifests {
        list.iter()
            .map(|(p, t)| (RepoPath::try_from(*p).unwrap(), (*t).to_owned()))
            .collect()
    }

    fn cands(e: &Effective, spec: &str) -> Option<Vec<String>> {
        e.path_candidates(spec).map(|(v, _)| {
            v.into_iter()
                .map(|b| String::from_utf8(b).unwrap())
                .collect()
        })
    }

    #[test]
    fn star_pattern_with_two_targets() {
        let m = manifests(&[(
            "app/tsconfig.json",
            r#"{"compilerOptions": {"baseUrl": "./src", "paths": {"@x/*": ["gen/*", "lib/*"]}}}"#,
        )]);
        let c = Configs::build(&m);
        let e = c.governing(b"app/src/a.ts").unwrap();
        assert_eq!(e.base_url.as_deref(), Some(&b"app/src"[..]));
        assert_eq!(
            cands(e, "@x/y/z").unwrap(),
            ["app/src/gen/y/z", "app/src/lib/y/z"]
        );
        assert_eq!(cands(e, "@y/z"), None);
        assert!(c.governing(b"other/a.ts").is_none());
    }

    #[test]
    fn exact_beats_star_and_longest_prefix_wins() {
        let m = manifests(&[(
            "tsconfig.json",
            r#"{"compilerOptions": {"paths": {
                "*": ["types/*"],
                "@a/*": ["a/*"],
                "@a/b/*": ["ab/*"],
                "@a/b/c": ["exact"]
            }}}"#,
        )]);
        let c = Configs::build(&m);
        let e = c.governing(b"x.ts").unwrap();
        // No baseUrl: relative to the config's folder.
        assert_eq!(cands(e, "@a/b/c").unwrap(), ["exact"]);
        assert_eq!(cands(e, "@a/b/d").unwrap(), ["ab/d"]);
        assert_eq!(cands(e, "@a/q").unwrap(), ["a/q"]);
        assert_eq!(cands(e, "lodash").unwrap(), ["types/lodash"]);
    }

    #[test]
    fn extends_relative_and_package() {
        let m = manifests(&[
            (
                "tsconfig.base.json",
                r#"{"compilerOptions": {"baseUrl": ".", "paths": {"@/*": ["src/*"]}}}"#,
            ),
            (
                "pkg/tsconfig.json",
                "{ // child\n \"extends\": [\"@tsconfig/node20\", \"../tsconfig.base\"],\n}",
            ),
            (
                "pkg2/tsconfig.json",
                r#"{"extends": "../tsconfig.base.json", "compilerOptions": {"baseUrl": "lib"}}"#,
            ),
            ("pkg3/jsconfig.json", r#"{"extends": "./missing.json"}"#),
        ]);
        let c = Configs::build(&m);
        let e = c.governing(b"pkg/src/a.ts").unwrap();
        // The base's baseUrl and paths, relative to the base's folder.
        assert_eq!(e.base_url.as_deref(), Some(&b""[..]));
        assert_eq!(cands(e, "@/x").unwrap(), ["src/x"]);
        // A child's baseUrl overrides, and paths follow it.
        let e2 = c.governing(b"pkg2/a.ts").unwrap();
        assert_eq!(cands(e2, "@/x").unwrap(), ["pkg2/lib/src/x"]);
        assert!(c.governing(b"pkg3/a.js").is_some());
        assert_eq!(c.counts.extends_package, 1);
        assert_eq!(c.counts.extends_followed, 2);
        assert_eq!(c.counts.extends_missing, 1);
        // tsconfig.base.json is read once.
        assert_eq!(c.counts.read, 4);
    }

    #[test]
    fn extends_cycle_terminates() {
        let m = manifests(&[
            ("a/tsconfig.json", r#"{"extends": "../b/tsconfig.json"}"#),
            ("b/tsconfig.json", r#"{"extends": "../a/tsconfig.json"}"#),
        ]);
        let c = Configs::build(&m);
        assert!(c.governing(b"a/x.ts").is_some());
        assert!(c.governing(b"b/x.ts").is_some());
        assert!(c.counts.extends_missing >= 1);
        assert_eq!(c.counts.read, 2);
        // Each sees the other's `paths`, whichever is built first.
        let m = manifests(&[
            (
                "a/tsconfig.json",
                r#"{"extends": "../b/tsconfig.json", "compilerOptions": {"paths": {"@a/*": ["*"]}}}"#,
            ),
            ("b/tsconfig.json", r#"{"extends": "../a/tsconfig.json"}"#),
        ]);
        let c = Configs::build(&m);
        assert!(c.governing(b"a/x.ts").unwrap().paths.is_some());
        assert!(c.governing(b"b/x.ts").unwrap().paths.is_some());
    }

    #[test]
    fn malformed_is_skipped_and_the_parent_governs() {
        let m = manifests(&[
            (
                "tsconfig.json",
                r#"{"compilerOptions": {"baseUrl": "src"}}"#,
            ),
            ("a/tsconfig.json", "{ not json"),
            (
                "b/tsconfig.json",
                r#"{"compilerOptions": {"baseUrl": "."}}"#,
            ),
            (
                "b/jsconfig.json",
                r#"{"compilerOptions": {"baseUrl": "js"}}"#,
            ),
        ]);
        let c = Configs::build(&m);
        assert_eq!(c.counts.malformed, 1);
        let e = c.governing(b"a/x.ts").unwrap();
        assert_eq!(e.base_url.as_deref(), Some(&b"src"[..]));
        // tsconfig.json wins over jsconfig.json in one folder.
        let e = c.governing(b"b/x.ts").unwrap();
        assert_eq!(e.base_url.as_deref(), Some(&b"b"[..]));
    }
}
