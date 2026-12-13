//! Packages of the repository from their `package.json`: `name`,
//! `exports`, `main`, `module` and `types`. A package's entry for a subpath
//! is a list of paths relative to its folder, in the order to try them.

use std::collections::HashMap;

use serde_json::Value;

use super::jsonc;
use super::specifier::dir_of;
use crate::core::Repo;
use crate::lang::Manifests;

/// One package of the repository.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Package {
    /// The folder holding `package.json`.
    pub(crate) root: Vec<u8>,
    pub(crate) name: String,
    exports: Option<Value>,
    main: Option<String>,
    module: Option<String>,
    types: Option<String>,
}

/// The conditions tried first, in this order; any others follow in key
/// order.
const CONDITIONS: [&str; 4] = ["types", "import", "default", "require"];

fn conditions(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| conditions(x, out)),
        Value::Object(m) => {
            for c in CONDITIONS {
                if let Some(x) = m.get(c) {
                    conditions(x, out);
                }
            }
            let mut rest: Vec<(&String, &Value)> = m
                .iter()
                .filter(|(k, _)| !CONDITIONS.contains(&k.as_str()))
                .collect();
            rest.sort_by(|a, b| a.0.cmp(b.0));
            rest.into_iter().for_each(|(_, x)| conditions(x, out));
        }
        _ => {}
    }
}

impl Package {
    fn from_json(root: Vec<u8>, v: &Value, fallback_name: Option<&str>) -> Option<Self> {
        let obj = v.as_object();
        let s = |k: &str| {
            obj.and_then(|o| o.get(k))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let name = s("name").or_else(|| fallback_name.map(str::to_owned))?;
        Some(Package {
            root,
            name,
            exports: obj.and_then(|o| o.get("exports")).cloned(),
            main: s("main"),
            module: s("module"),
            types: s("types").or_else(|| s("typings")),
        })
    }

    /// Whether the package has an `exports` field (then nothing outside it
    /// is reachable by name).
    pub(crate) fn has_exports(&self) -> bool {
        self.exports.is_some()
    }

    /// The paths `subpath` (`.` or `./x`) names, from `exports`, in order.
    /// Empty when `exports` does not list it.
    pub(crate) fn exports_entry(&self, subpath: &str) -> Vec<String> {
        let mut out = Vec::new();
        let Some(e) = &self.exports else { return out };
        let map = match e {
            Value::Object(m) if m.keys().any(|k| k.starts_with('.')) => m,
            _ => {
                if subpath == "." {
                    conditions(e, &mut out);
                }
                return out;
            }
        };
        if let Some(v) = map.get(subpath) {
            conditions(v, &mut out);
            return out;
        }
        // A `*` pattern: the longest prefix wins.
        let mut best: Option<(&str, &str, &Value)> = None;
        for (k, v) in map {
            let Some(i) = k.find('*') else { continue };
            let (pre, suf) = (&k[..i], &k[i + 1..]);
            if subpath.len() >= pre.len() + suf.len()
                && subpath.starts_with(pre)
                && subpath.ends_with(suf)
                && best.is_none_or(|(bp, _, _)| pre.len() > bp.len())
            {
                best = Some((pre, suf, v));
            }
        }
        if let Some((pre, suf, v)) = best {
            let cap = &subpath[pre.len()..subpath.len() - suf.len()];
            let mut raw = Vec::new();
            conditions(v, &mut raw);
            out.extend(raw.into_iter().map(|t| t.replace('*', cap)));
        }
        out
    }

    /// The paths the package's main entry names, in order: `main`,
    /// `module`, `types`.
    pub(crate) fn main_entry(&self) -> Vec<String> {
        [&self.main, &self.module, &self.types]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }
}

/// Every package of the repository.
#[derive(Debug, Default)]
pub(crate) struct Packages {
    list: Vec<Package>,
    by_name: HashMap<String, usize>,
    by_root: HashMap<Vec<u8>, usize>,
    /// `package.json` files that are not JSON.
    pub(crate) malformed: u64,
}

impl Packages {
    /// From the `package.json` texts among `manifests`, and the
    /// `package.json` units of `repo` whose text was not given (by unit
    /// name). Two packages with one name: the first by folder wins.
    pub(crate) fn build(repo: &Repo, manifests: &Manifests) -> Self {
        let mut list = Vec::new();
        let mut malformed = 0;
        for (p, text) in manifests {
            if p.file_name() != Some(b"package.json") {
                continue;
            }
            let root = dir_of(p.as_bytes()).to_vec();
            match jsonc::parse(text) {
                Some(v) => {
                    let unit = repo
                        .units()
                        .iter()
                        .find(|u| u.root.as_bytes() == root.as_slice())
                        .map(|u| u.name);
                    list.extend(Package::from_json(root, &v, unit));
                }
                None => malformed += 1,
            }
        }
        for u in repo.units() {
            if u.manifest == "package.json"
                && !u.name.is_empty()
                && !list.iter().any(|p| p.root == u.root.as_bytes())
            {
                list.extend(Package::from_json(
                    u.root.as_bytes().to_vec(),
                    &Value::Null,
                    Some(u.name),
                ));
            }
        }
        list.sort_by(|a, b| a.root.cmp(&b.root));
        let mut by_name = HashMap::new();
        let mut by_root = HashMap::new();
        for (i, p) in list.iter().enumerate() {
            by_name.entry(p.name.clone()).or_insert(i);
            by_root.insert(p.root.clone(), i);
        }
        Packages {
            list,
            by_name,
            by_root,
            malformed,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    /// The package a bare specifier names, and the subpath (`.` or `./x`).
    pub(crate) fn find(&self, spec: &str) -> Option<(&Package, String)> {
        let mut segs = spec.splitn(3, '/');
        let first = segs.next()?;
        let (name_len, rest_start) = if first.starts_with('@') {
            let second = segs.next()?;
            let n = first.len() + 1 + second.len();
            (n, n + 1)
        } else {
            (first.len(), first.len() + 1)
        };
        let name = &spec[..name_len];
        let p = &self.list[*self.by_name.get(name)?];
        let sub = if rest_start >= spec.len() {
            ".".to_owned()
        } else {
            format!("./{}", &spec[rest_start..])
        };
        Some((p, sub))
    }

    /// The package whose folder is `dir`.
    pub(crate) fn at(&self, dir: &[u8]) -> Option<&Package> {
        self.by_root.get(dir).map(|&i| &self.list[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pkg(v: Value) -> Package {
        Package::from_json(b"p".to_vec(), &v, None).unwrap()
    }

    #[test]
    fn exports_string_conditions_and_subpaths() {
        let p = pkg(json!({"name": "a", "exports": "./dist/index.js"}));
        assert_eq!(p.exports_entry("."), ["./dist/index.js"]);
        assert!(p.exports_entry("./x").is_empty());

        let p = pkg(json!({"name": "a", "exports": {
            "node": "./n.js", "require": "./r.cjs", "import": "./i.mjs", "types": "./t.d.ts"
        }}));
        assert_eq!(
            p.exports_entry("."),
            ["./t.d.ts", "./i.mjs", "./r.cjs", "./n.js"]
        );

        let p = pkg(json!({"name": "a", "exports": {
            ".": {"import": "./i.js", "default": "./d.js"},
            "./util": "./src/util.ts",
            "./feat/*": {"types": "./types/feat/*.d.ts", "default": "./lib/feat/*.js"},
            "./feat/deep/*": "./deep/*.js",
            "./internal/*": null
        }}));
        assert_eq!(p.exports_entry("."), ["./i.js", "./d.js"]);
        assert_eq!(p.exports_entry("./util"), ["./src/util.ts"]);
        assert_eq!(
            p.exports_entry("./feat/x"),
            ["./types/feat/x.d.ts", "./lib/feat/x.js"]
        );
        assert_eq!(p.exports_entry("./feat/deep/y"), ["./deep/y.js"]);
        assert!(p.exports_entry("./internal/z").is_empty());
        assert!(p.exports_entry("./nope").is_empty());
    }

    #[test]
    fn main_module_types() {
        let p = pkg(json!({"name": "a", "main": "lib/a.js", "typings": "a.d.ts"}));
        assert_eq!(p.main_entry(), ["lib/a.js", "a.d.ts"]);
        assert!(!p.has_exports());
    }

    #[test]
    fn find_by_scoped_and_plain_names() {
        let ps = Packages {
            list: vec![pkg(json!({"name": "@s/x"})), pkg(json!({"name": "y"}))],
            by_name: [("@s/x".to_owned(), 0), ("y".to_owned(), 1)].into(),
            by_root: HashMap::new(),
            malformed: 0,
        };
        let (p, sub) = ps.find("@s/x").unwrap();
        assert_eq!((p.name.as_str(), sub.as_str()), ("@s/x", "."));
        let (p, sub) = ps.find("@s/x/a/b").unwrap();
        assert_eq!((p.name.as_str(), sub.as_str()), ("@s/x", "./a/b"));
        let (_, sub) = ps.find("y/z").unwrap();
        assert_eq!(sub, "./z");
        assert!(ps.find("@s").is_none());
        assert!(ps.find("z").is_none());
        assert!(ps.find("@s/y").is_none());
    }
}
