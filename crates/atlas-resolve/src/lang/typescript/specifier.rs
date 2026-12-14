//! Import specifier to file (SDD 18.3 step 2: "TypeScript path mapping and
//! package exports"). Paths are bytes and case-sensitive (SDD 21).
//!
//! In order:
//! 1. An asset (`./logo.svg`, `./a.css?inline`): no edge, counted.
//! 2. Relative (`./`, `../`): joined with the importing file's folder.
//! 3. The governing config's `paths` (the best pattern, each target in
//!    order), then its `baseUrl`.
//! 4. A package of the repository by name: its `exports` for the subpath,
//!    else `main`, `module`, `types`, else the subpath or `index` in its
//!    folder. An entry that is not in the repository (a build output) is
//!    mapped back to source by dropping leading folders and trying `src/`
//!    with source extensions: Likely, not Resolved.
//! 5. Otherwise a package outside the repository, or a builtin (`node:fs`):
//!    no edge, counted outside. A bare specifier that looks like a bundler
//!    alias (`@/x`, `~/x`, `#x`) is counted unresolved instead.
//!
//! A candidate path is tried as written, then (for a `.js`, `.jsx`, `.mjs`
//! or `.cjs` specifier) with the TypeScript extension, then with each of
//! [`EXTENSIONS`], then, for a folder that is a package, its main entry,
//! then as a folder's `index` with each extension (also when the folder is
//! a package whose main entry is not in the repository: TypeScript falls
//! back to `index` when the entry file is missing; only a package with no
//! `index` of its own is mapped back). Implementation files
//! come before `.d.ts`, so edges land on code.

use atlas_core::RepoPath;

use super::config::Configs;
use super::packages::{Package, Packages};
use crate::core::{FileIdx, Repo};

/// Extensions tried after the path as written, in order.
pub const EXTENSIONS: [&str; 10] = [
    ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts", ".d.ts", ".json",
];

/// Extensions of files an import loads as an asset, not code (SDD 6.1
/// `Loads` edges, out of scope here).
const ASSETS: &[&str] = &[
    "css",
    "scss",
    "sass",
    "less",
    "styl",
    "pcss",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "avif",
    "ico",
    "bmp",
    "tif",
    "tiff",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "eot",
    "mp3",
    "mp4",
    "wav",
    "ogg",
    "webm",
    "flac",
    "aac",
    "mov",
    "html",
    "htm",
    "md",
    "mdx",
    "txt",
    "wasm",
    "glsl",
    "vert",
    "frag",
    "wgsl",
    "yaml",
    "yml",
    "csv",
    "xml",
    "pdf",
    "zip",
    "excalidraw",
    "excalidrawlib",
    "graphql",
    "gql",
    "toml",
];

/// How a specifier reached its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rule {
    Relative,
    Paths,
    BaseUrl,
    /// A repository package's entry, found as written.
    Package,
    /// A repository package's entry mapped back from a build output: Likely.
    PackageMapped,
}

/// Why a specifier was not followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Miss {
    /// A relative or absolute path to no file.
    Path,
    /// A `paths` pattern matched, and no target is a file.
    Paths,
    /// A repository package by name, and no entry is a file.
    Package,
    /// Looks like a bundler alias (`@/`, `~/`, `#`) that no config maps.
    Alias,
}

/// Where a specifier leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spec {
    File(FileIdx, Rule),
    Outside,
    Asset,
    Unresolved(Miss),
}

/// The folder of a path as bytes (`b""` at the root).
pub(crate) fn dir_of(p: &[u8]) -> &[u8] {
    match p.iter().rposition(|&b| b == b'/') {
        Some(i) => &p[..i],
        None => b"",
    }
}

/// `rel` (with `.`, `..` and empty segments) joined to the folder `dir`;
/// `None` when it climbs above the root.
pub(crate) fn join(dir: &[u8], rel: &str) -> Option<Vec<u8>> {
    let mut segs: Vec<&[u8]> = dir
        .split(|&b| b == b'/')
        .filter(|s| !s.is_empty())
        .collect();
    for s in rel.as_bytes().split(|&b| b == b'/') {
        match s {
            b"" | b"." => {}
            b".." => {
                segs.pop()?;
            }
            s => segs.push(s),
        }
    }
    Some(segs.join(&b'/'))
}

/// The extension of the last segment, without the dot.
fn extension(spec: &str) -> Option<&str> {
    let last = spec.rsplit('/').next()?;
    let i = last.rfind('.')?;
    (i > 0).then(|| &last[i + 1..])
}

fn is_asset(spec: &str) -> bool {
    let clean = spec.split(['?', '#']).next().unwrap_or(spec);
    // `?raw`, `?url` and friends load any file as data.
    clean.len() < spec.len() && spec[clean.len()..].starts_with('?')
        || extension(clean).is_some_and(|e| ASSETS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The rule for a hit found by [`Resolver::probe`] under `outer`: a folder
/// entry mapped back from a build output stays Likely.
fn via(probed: Rule, outer: Rule) -> Rule {
    if probed == Rule::PackageMapped {
        probed
    } else {
        outer
    }
}

/// Resolves specifiers against one repository.
pub(crate) struct Resolver<'r> {
    pub(crate) repo: &'r Repo<'r>,
    pub(crate) configs: &'r Configs,
    pub(crate) packages: &'r Packages,
}

impl Resolver<'_> {
    fn file(&self, path: &[u8]) -> Option<FileIdx> {
        if path.is_empty() {
            return None;
        }
        let p = RepoPath::from_bytes(path.to_vec()).ok()?;
        self.repo.file_index(&p)
    }

    /// A path as a file, with extensions (see the module docs); `entries`
    /// also tries a package folder's main entry.
    fn probe(&self, base: &[u8], entries: bool) -> Option<(FileIdx, Rule)> {
        if let Some(f) = self.file(base) {
            return Some((f, Rule::Relative));
        }
        let swaps: &[(&[u8], &[&[u8]])] = &[
            (b".js", &[b".ts", b".tsx"]),
            (b".jsx", &[b".tsx"]),
            (b".mjs", &[b".mts"]),
            (b".cjs", &[b".cts"]),
        ];
        for (from, tos) in swaps {
            if let Some(stem) = base.strip_suffix(*from) {
                for to in *tos {
                    if let Some(f) = self.file(&[stem, to].concat()) {
                        return Some((f, Rule::Relative));
                    }
                }
            }
        }
        for e in EXTENSIONS {
            if let Some(f) = self.file(&[base, e.as_bytes()].concat()) {
                return Some((f, Rule::Relative));
            }
        }
        if entries
            && let Some(p) = self.packages.at(base)
            && let Some(hit) = self.package_entry(p, ".")
        {
            // An entry that is not in the repository (a build output not
            // built): TypeScript falls back to the folder's `index`.
            if hit.1 == Rule::PackageMapped
                && let Some(f) = self.folder_index(base)
            {
                return Some((f, Rule::Relative));
            }
            return Some(hit);
        }
        self.folder_index(base).map(|f| (f, Rule::Relative))
    }

    /// The folder's `index` file, with each extension in turn.
    fn folder_index(&self, base: &[u8]) -> Option<FileIdx> {
        for e in EXTENSIONS {
            let mut p = base.to_vec();
            if !p.is_empty() {
                p.push(b'/');
            }
            p.extend_from_slice(b"index");
            p.extend_from_slice(e.as_bytes());
            if let Some(f) = self.file(&p) {
                return Some(f);
            }
        }
        None
    }

    /// The file a package's entry for `sub` names: each candidate as
    /// written first, then each mapped back to source.
    fn package_entry(&self, p: &Package, sub: &str) -> Option<(FileIdx, Rule)> {
        let cands = if p.has_exports() {
            p.exports_entry(sub)
        } else if sub == "." {
            p.main_entry()
        } else {
            vec![sub.to_owned()]
        };
        let paths: Vec<Vec<u8>> = cands.iter().filter_map(|c| join(&p.root, c)).collect();
        // Implementation files before declarations (`types` comes first
        // among the conditions, but edges should land on code).
        let decl = |c: &Vec<u8>| {
            [&b".d.ts"[..], b".d.mts", b".d.cts"]
                .iter()
                .any(|e| c.ends_with(e))
        };
        for c in paths
            .iter()
            .filter(|c| !decl(c))
            .chain(paths.iter().filter(|c| decl(c)))
        {
            if let Some((f, _)) = self.probe(c, false) {
                return Some((f, Rule::Package));
            }
        }
        if !p.has_exports() && sub == "." {
            for e in EXTENSIONS {
                let mut path = p.root.clone();
                if !path.is_empty() {
                    path.push(b'/');
                }
                path.extend_from_slice(b"index");
                path.extend_from_slice(e.as_bytes());
                if let Some(f) = self.file(&path) {
                    return Some((f, Rule::Package));
                }
            }
        }
        // The mapped path keeps at least the segments the subpath named.
        let keep = sub
            .trim_start_matches('.')
            .split('/')
            .filter(|s| !s.is_empty())
            .count()
            .max(1);
        for c in &paths {
            if let Some(f) = self.map_back(&p.root, c, keep) {
                return Some((f, Rule::PackageMapped));
            }
        }
        None
    }

    /// A build output path under `root` mapped back to a source file: drop
    /// the output extension, then leading folders one at a time, trying
    /// `src/<rest>` and `<rest>` with source extensions. At least `keep`
    /// trailing segments stay, so a subpath never lands on an unrelated
    /// file with the same last name.
    fn map_back(&self, root: &[u8], path: &[u8], keep: usize) -> Option<FileIdx> {
        let rel = path.strip_prefix(root)?;
        let rel = rel.strip_prefix(b"/").unwrap_or(rel);
        let mut rel = rel.to_vec();
        for ext in [
            &b".d.ts"[..],
            b".d.mts",
            b".d.cts",
            b".js",
            b".mjs",
            b".cjs",
            b".jsx",
        ] {
            if let Some(s) = rel.strip_suffix(ext) {
                rel.truncate(s.len());
                break;
            }
        }
        let segs: Vec<&[u8]> = rel
            .split(|&b| b == b'/')
            .filter(|s| !s.is_empty())
            .collect();
        for k in 0..=segs.len().saturating_sub(keep) {
            let rest = segs[k..].join(&b'/');
            for pre in [&b"src/"[..], b""] {
                let mut base = root.to_vec();
                if !base.is_empty() {
                    base.push(b'/');
                }
                base.extend_from_slice(pre);
                base.extend_from_slice(&rest);
                if let Some((f, _)) = self.probe(&base, false) {
                    return Some(f);
                }
            }
        }
        None
    }

    /// Where `spec`, imported by the file at `from`, leads.
    pub(crate) fn resolve(&self, from: &[u8], spec: &str) -> Spec {
        if spec.is_empty() {
            return Spec::Unresolved(Miss::Path);
        }
        if is_asset(spec) {
            return Spec::Asset;
        }
        let dir = dir_of(from);
        if spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../") {
            return match join(dir, spec).and_then(|p| self.probe(&p, true)) {
                Some((f, r)) => Spec::File(f, via(r, Rule::Relative)),
                None => Spec::Unresolved(Miss::Path),
            };
        }
        if spec.starts_with('/') {
            return Spec::Unresolved(Miss::Path);
        }
        if spec.contains(':') {
            // `node:fs`, `bun:test`, `virtual:x`, a URL.
            return Spec::Outside;
        }
        let mut paths_matched = false;
        if let Some(cfg) = self.configs.governing(from) {
            if let Some((cands, catch_all)) = cfg.path_candidates(spec) {
                // A catch-all `*` pattern also covers outside packages.
                paths_matched = !catch_all;
                for c in cands {
                    if let Some((f, r)) = self.probe(&c, true) {
                        return Spec::File(f, via(r, Rule::Paths));
                    }
                }
            }
            if let Some(base) = &cfg.base_url
                && let Some(p) = join(base, spec)
                && let Some((f, r)) = self.probe(&p, true)
            {
                return Spec::File(f, via(r, Rule::BaseUrl));
            }
        }
        if let Some((p, sub)) = self.packages.find(spec) {
            return match self.package_entry(p, &sub) {
                Some((f, r)) => Spec::File(f, r),
                None => Spec::Unresolved(Miss::Package),
            };
        }
        if paths_matched {
            Spec::Unresolved(Miss::Paths)
        } else if spec.starts_with("@/") || spec.starts_with('~') || spec.starts_with('#') {
            Spec::Unresolved(Miss::Alias)
        } else {
            Spec::Outside
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins() {
        let j = |d: &str, r: &str| join(d.as_bytes(), r).map(|v| String::from_utf8(v).unwrap());
        assert_eq!(j("a/b", "./c").as_deref(), Some("a/b/c"));
        assert_eq!(j("a/b", "../c/./d").as_deref(), Some("a/c/d"));
        assert_eq!(j("", "./c").as_deref(), Some("c"));
        assert_eq!(j("a", "../..").as_deref(), None);
        assert_eq!(j("a", "..").as_deref(), Some(""));
        assert_eq!(dir_of(b"a/b/c.ts"), b"a/b");
        assert_eq!(dir_of(b"c.ts"), b"");
    }

    #[test]
    fn assets() {
        assert!(is_asset("./logo.svg"));
        assert!(is_asset("./a.CSS"));
        assert!(is_asset("../fonts/x.woff2"));
        assert!(is_asset("./worker.ts?worker"));
        assert!(is_asset("pkg/dist/style.css"));
        assert!(!is_asset("./a"));
        assert!(!is_asset("./a.js"));
        assert!(!is_asset("./data.json"));
        assert!(!is_asset("./.hidden"));
        assert!(!is_asset("lodash"));
    }

    /// A repository of empty files at `paths`, resolved with `manifests`.
    fn with_repo(paths: &[&str], manifests: &[(&str, &str)], check: impl Fn(&Resolver)) {
        use atlas_core::{FileRefs, Lang, NodeId, NodeKind};
        let paths: Vec<RepoPath> = paths
            .iter()
            .map(|p| RepoPath::try_from(*p).unwrap())
            .collect();
        let refs = FileRefs::default();
        let files = paths
            .iter()
            .map(|p| crate::core::FileInput {
                file: NodeId::derive(p, "", NodeKind::File),
                path: p,
                lang: Lang::TypeScript,
                unit: None,
                flags: Default::default(),
                symbols: &[],
                refs: &refs,
            })
            .collect();
        let repo = Repo::new(files, Vec::new()).unwrap();
        let m: crate::lang::Manifests = manifests
            .iter()
            .map(|(p, t)| (RepoPath::try_from(*p).unwrap(), (*t).to_owned()))
            .collect();
        let configs = Configs::build(&m);
        let packages = Packages::build(&repo, &m);
        check(&Resolver {
            repo: &repo,
            configs: &configs,
            packages: &packages,
        });
    }

    fn path_of(r: &Resolver, s: Spec) -> Option<(String, Rule)> {
        match s {
            Spec::File(f, rule) => Some((
                String::from_utf8(r.repo.file(f).path.as_bytes().to_vec()).unwrap(),
                rule,
            )),
            _ => None,
        }
    }

    #[test]
    fn relative_extensions_index_and_js_to_ts() {
        with_repo(
            &[
                "src/a.ts",
                "src/b.js",
                "src/b.d.ts",
                "src/c.tsx",
                "src/dir/index.ts",
                "src/m.mts",
                "src/data.json",
            ],
            &[],
            |r| {
                let at = |spec: &str| path_of(r, r.resolve(b"src/x.ts", spec));
                let rel = |p: &str| Some((p.to_owned(), Rule::Relative));
                assert_eq!(at("./a"), rel("src/a.ts"));
                assert_eq!(at("./a.js"), rel("src/a.ts"));
                assert_eq!(at("./c.js"), rel("src/c.tsx"));
                assert_eq!(at("./c.jsx"), rel("src/c.tsx"));
                assert_eq!(at("./m.mjs"), rel("src/m.mts"));
                // Code before `.d.ts`.
                assert_eq!(at("./b"), rel("src/b.js"));
                assert_eq!(at("./dir"), rel("src/dir/index.ts"));
                assert_eq!(at("./dir/"), rel("src/dir/index.ts"));
                assert_eq!(at("../src/data.json"), rel("src/data.json"));
                assert_eq!(at("."), None);
                assert_eq!(
                    r.resolve(b"src/x.ts", "./nope"),
                    Spec::Unresolved(Miss::Path)
                );
                assert_eq!(
                    r.resolve(b"src/x.ts", "../../up"),
                    Spec::Unresolved(Miss::Path)
                );
                assert_eq!(r.resolve(b"src/x.ts", "./a.css"), Spec::Asset);
                assert_eq!(r.resolve(b"src/x.ts", "react"), Spec::Outside);
                assert_eq!(r.resolve(b"src/x.ts", "node:fs"), Spec::Outside);
                assert_eq!(r.resolve(b"src/x.ts", "@/x"), Spec::Unresolved(Miss::Alias));
                assert_eq!(
                    r.resolve(b"src/x.ts", "#int"),
                    Spec::Unresolved(Miss::Alias)
                );
            },
        );
    }

    #[test]
    fn paths_then_base_url() {
        with_repo(
            &["lib/x/y.ts", "src/util.ts"],
            &[(
                "tsconfig.json",
                r#"{"compilerOptions": {"baseUrl": "src", "paths": {"@x/*": ["../gen/*", "../lib/x/*"], "@none/*": ["nowhere/*"]}}}"#,
            )],
            |r| {
                assert_eq!(
                    path_of(r, r.resolve(b"src/a.ts", "@x/y")),
                    Some(("lib/x/y.ts".into(), Rule::Paths))
                );
                assert_eq!(
                    path_of(r, r.resolve(b"src/a.ts", "util")),
                    Some(("src/util.ts".into(), Rule::BaseUrl))
                );
                assert_eq!(
                    r.resolve(b"src/a.ts", "@none/q"),
                    Spec::Unresolved(Miss::Paths)
                );
            },
        );
    }

    #[test]
    fn packages_exports_main_index_and_folder_entry() {
        with_repo(
            &[
                "p/a/src/index.ts",
                "p/a/src/sub/x.ts",
                "p/b/lib/main.js",
                "p/c/index.js",
                "p/c/other.ts",
                "p/d/index.ts",
                "p/d/real.ts",
            ],
            &[
                (
                    "p/a/package.json",
                    r#"{"name": "@s/a", "exports": {".": "./dist/index.js", "./sub/*": {"types": "./dist/sub/*.d.ts"}}}"#,
                ),
                (
                    "p/b/package.json",
                    r#"{"name": "b", "main": "lib/main.js"}"#,
                ),
                ("p/c/package.json", r#"{"name": "c"}"#),
                ("p/d/package.json", r#"{"name": "d", "main": "real.ts"}"#),
                ("p/e/package.json", "{ bad"),
            ],
            |r| {
                let at = |spec: &str| path_of(r, r.resolve(b"app/x.ts", spec));
                assert_eq!(
                    at("@s/a"),
                    Some(("p/a/src/index.ts".into(), Rule::PackageMapped))
                );
                assert_eq!(
                    at("@s/a/sub/x"),
                    Some(("p/a/src/sub/x.ts".into(), Rule::PackageMapped))
                );
                assert_eq!(
                    r.resolve(b"app/x.ts", "@s/a/other"),
                    Spec::Unresolved(Miss::Package)
                );
                assert_eq!(at("b"), Some(("p/b/lib/main.js".into(), Rule::Package)));
                assert_eq!(at("c"), Some(("p/c/index.js".into(), Rule::Package)));
                assert_eq!(at("c/other"), Some(("p/c/other.ts".into(), Rule::Package)));
                // A folder that is a package: its `main` before `index`.
                assert_eq!(
                    path_of(r, r.resolve(b"p/x.ts", "./d")),
                    Some(("p/d/real.ts".into(), Rule::Relative))
                );
                assert_eq!(r.packages.malformed, 1);
            },
        );
    }

    #[test]
    fn review_cases() {
        with_repo(
            &[
                "core/src/index.ts",
                "q/src/index.ts",
                "q/types.d.ts",
                "q/index.js",
                "q/index.d.ts",
                "lib/index.ts",
                "lib/src/index.ts",
                "lib/a.ts",
                "lib/x/b.ts",
            ],
            &[
                (
                    "core/package.json",
                    r#"{"name": "core", "main": "dist/index.js"}"#,
                ),
                (
                    "q/package.json",
                    r#"{"name": "q", "exports": {".": {"types": "./index.d.ts", "default": "./index.js"}, "./feat/*": "./dist/feat/*.js"}}"#,
                ),
                (
                    "tsconfig.json",
                    r#"{"compilerOptions": {"paths": {"*": ["types/*"]}}}"#,
                ),
                (
                    "lib/package.json",
                    r#"{"name": "lib", "types": "./dist/types/index.d.ts", "main": "./dist/index.js"}"#,
                ),
            ],
            |r| {
                // A folder import through a package's mapped main is Likely.
                assert_eq!(
                    path_of(r, r.resolve(b"app/x.ts", "../core")),
                    Some(("core/src/index.ts".into(), Rule::PackageMapped))
                );
                // A catch-all `paths` entry leaves outside packages outside.
                assert_eq!(r.resolve(b"app/x.ts", "react"), Spec::Outside);
                // Code before declarations, whatever the condition order.
                assert_eq!(
                    path_of(r, r.resolve(b"app/x.ts", "q")),
                    Some(("q/index.js".into(), Rule::Package))
                );
                // A folder package whose entry is not built: its own
                // `index`, Resolved, before the mapped-back entry.
                assert_eq!(
                    path_of(r, r.resolve(b"lib/a.ts", ".")),
                    Some(("lib/index.ts".into(), Rule::Relative))
                );
                assert_eq!(
                    path_of(r, r.resolve(b"lib/x/b.ts", "..")),
                    Some(("lib/index.ts".into(), Rule::Relative))
                );
                // A subpath is not mapped back onto an unrelated `index`.
                assert_eq!(
                    r.resolve(b"app/x.ts", "q/feat/index"),
                    Spec::Unresolved(Miss::Package)
                );
            },
        );
    }
}
