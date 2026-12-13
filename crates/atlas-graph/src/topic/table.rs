//! The topic table (decision 0038, story #347): plain words such as
//! "database" or "API", each with the evidence Atlas can check without
//! running code. Atlas ships a table as data (`data/topics.toml`); a
//! project's `.atlas/topics.toml` adds topics and overrides shipped ones
//! by id (a topic with the same id replaces the shipped one whole).
//!
//! A project's file is repository data: it is parsed strictly (unknown
//! keys are errors), its size and lists are capped, and every value is
//! checked. Folder names are single path segments, never paths, so a file
//! cannot point a query anywhere: matching only compares names against
//! the paths already in the store. A bad file is an error value, never a
//! panic.
//!
//! **Format.** One `[[topic]]` block per topic:
//!
//! ```toml
//! [[topic]]
//! id = "database"            # lower case a-z, 0-9 and '-'
//! title = "Data storage"     # shown to the user
//! aliases = ["db", "sql"]    # other ways to type the topic
//! words = ["database", "db"] # whole identifier, comment and string words
//! folders = ["migrations"]   # folder names (one path segment each)
//! kinds = ["data"]           # kinds of file: source, test, data, config,
//!                            # asset, doc, generated, vendored
//! [topic.packages]           # packages as imported, per ecosystem
//! cargo = ["sqlx"]           # Rust crate names ('-' or '_')
//! pypi = ["sqlalchemy"]      # Python top-level module names
//! npm = ["pg", "@prisma/client"]
//! ```

use std::collections::BTreeMap;

use atlas_core::FileKind;
use atlas_core::text::{MAX_WORD_BYTES, MIN_WORD_BYTES, lower};
use serde::Deserialize;

/// The shipped table.
pub const SHIPPED: &str = include_str!("../../data/topics.toml");

/// Largest topic file read, in bytes. A project's file is read with this
/// cap; a longer file is refused, not cut.
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// Most topics in one file.
pub const MAX_TOPICS: usize = 256;
/// Most entries in one list of a topic (aliases, words, folders, kinds,
/// and the packages of one ecosystem).
pub const MAX_LIST: usize = 128;
/// Longest id, title, alias or folder name, in bytes.
pub const MAX_NAME_BYTES: usize = 64;
/// Longest package name, in bytes.
pub const MAX_PACKAGE_BYTES: usize = 128;

/// A package ecosystem: decides which files' imports a package name is
/// compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ecosystem {
    /// Rust crates.
    Cargo,
    /// Python modules.
    Pypi,
    /// JavaScript and TypeScript packages.
    Npm,
}

impl Ecosystem {
    pub const ALL: [Ecosystem; 3] = [Ecosystem::Cargo, Ecosystem::Pypi, Ecosystem::Npm];

    pub fn name(self) -> &'static str {
        match self {
            Ecosystem::Cargo => "cargo",
            Ecosystem::Pypi => "pypi",
            Ecosystem::Npm => "npm",
        }
    }

    /// The ecosystem whose packages files of `lang` import.
    pub fn of(lang: atlas_core::Lang) -> Option<Ecosystem> {
        use atlas_core::Lang;
        match lang {
            Lang::Rust => Some(Ecosystem::Cargo),
            Lang::Python => Some(Ecosystem::Pypi),
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => Some(Ecosystem::Npm),
            _ => None,
        }
    }

    /// A package name as it is compared: lower case, and for Cargo `-`
    /// as `_` (a crate is imported with underscores).
    pub fn normal(self, name: &str) -> String {
        let l = name.to_ascii_lowercase();
        match self {
            Ecosystem::Cargo => l.replace('-', "_"),
            _ => l,
        }
    }
}

/// One topic, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topic {
    pub id: String,
    pub title: String,
    /// Lower case.
    pub aliases: Vec<String>,
    /// Lower-cased index words ([`atlas_core::text`]).
    pub words: Vec<String>,
    /// Lower-cased folder names.
    pub folders: Vec<String>,
    pub kinds: Vec<FileKind>,
    /// Package names per ecosystem, normalised ([`Ecosystem::normal`]).
    pub packages: BTreeMap<Ecosystem, Vec<String>>,
}

impl Topic {
    /// Every package of every ecosystem, with its ecosystem.
    pub fn all_packages(&self) -> impl Iterator<Item = (Ecosystem, &str)> {
        self.packages
            .iter()
            .flat_map(|(e, v)| v.iter().map(move |p| (*e, p.as_str())))
    }
}

/// Where a topic came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Shipped,
    Project,
}

/// The topics, in table order: shipped first, then a project's new ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopicTable {
    pub topics: Vec<(Topic, Source)>,
}

/// A topic file that could not be read. The message names the topic and
/// the field, or the TOML position, and quotes no more than a short value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopicError(pub String);

impl std::fmt::Display for TopicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TopicError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    topic: Vec<RawTopic>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTopic {
    id: String,
    title: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    words: Vec<String>,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    kinds: Vec<FileKind>,
    #[serde(default)]
    packages: RawPackages,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPackages {
    #[serde(default)]
    cargo: Vec<String>,
    #[serde(default)]
    pypi: Vec<String>,
    #[serde(default)]
    npm: Vec<String>,
}

/// At most 40 characters of a value, for an error message.
fn short(s: &str) -> String {
    let mut out: String = s.chars().take(40).filter(|c| !c.is_control()).collect();
    if s.chars().count() > 40 {
        out.push('…');
    }
    out
}

fn bad(topic: &str, what: &str, value: &str) -> TopicError {
    TopicError(format!(
        "topic '{}': {what}: '{}'",
        short(topic),
        short(value)
    ))
}

fn check_id(id: &str) -> Result<(), TopicError> {
    let ok = !id.is_empty()
        && id.len() <= MAX_NAME_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(TopicError(format!(
            "topic id '{}': use 1 to {MAX_NAME_BYTES} of a-z, 0-9 and '-'",
            short(id)
        )))
    }
}

fn check_len(id: &str, what: &str, n: usize) -> Result<(), TopicError> {
    if n > MAX_LIST {
        return Err(TopicError(format!(
            "topic '{}': more than {MAX_LIST} {what}",
            short(id)
        )));
    }
    Ok(())
}

/// A phrase a user may type: trimmed, lower case, inner whitespace as one
/// space.
pub fn phrase(s: &str) -> String {
    lower(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn alias(id: &str, a: &str) -> Result<String, TopicError> {
    let p = phrase(a);
    if p.is_empty() || p.len() > MAX_NAME_BYTES || p.chars().any(char::is_control) {
        return Err(bad(id, "alias must be 1 to 64 bytes of text", a));
    }
    Ok(p)
}

/// One index word: a single token of [`atlas_core::text`], lower-cased.
fn word(id: &str, w: &str) -> Result<String, TopicError> {
    let l = lower(w);
    let one_token = !l.is_empty() && l.chars().all(char::is_alphanumeric);
    if !one_token || !(MIN_WORD_BYTES..=MAX_WORD_BYTES).contains(&l.len()) {
        return Err(bad(
            id,
            "a word must be one run of letters and digits, 2 to 64 bytes",
            w,
        ));
    }
    Ok(l)
}

/// One folder name: a single path segment, never a path.
fn folder(id: &str, f: &str) -> Result<String, TopicError> {
    let ok = !f.is_empty()
        && f.len() <= MAX_NAME_BYTES
        && f != "."
        && f != ".."
        && !f.contains(['/', '\\', ':'])
        && !f.chars().any(char::is_control);
    if !ok {
        return Err(bad(
            id,
            "a folder must be one folder name (no '/', '\\', ':', '.' or '..')",
            f,
        ));
    }
    Ok(lower(f))
}

/// One package name: letters, digits and `-_.@/`, `@scope/name` at most
/// one `/`, never a relative or absolute path.
fn package(id: &str, eco: Ecosystem, p: &str) -> Result<String, TopicError> {
    let chars_ok = p
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@' | b'/'));
    let slashes = p.matches('/').count();
    let shape_ok = match eco {
        Ecosystem::Npm if p.starts_with('@') => slashes == 1 && !p.ends_with('/'),
        _ => slashes == 0 && !p.contains('@'),
    };
    let ok = !p.is_empty()
        && p.len() <= MAX_PACKAGE_BYTES
        && chars_ok
        && shape_ok
        && !p.starts_with('.')
        && !p.contains("..");
    if !ok {
        return Err(bad(id, &format!("not a {} package name", eco.name()), p));
    }
    Ok(eco.normal(p))
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(v.len());
    for s in v {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn topic(raw: RawTopic) -> Result<Topic, TopicError> {
    let id = raw.id;
    check_id(&id)?;
    let title = raw.title.unwrap_or_else(|| id.clone());
    if title.trim().is_empty()
        || title.len() > MAX_NAME_BYTES
        || title.chars().any(char::is_control)
    {
        return Err(bad(&id, "title must be 1 to 64 bytes of text", &title));
    }
    check_len(&id, "aliases", raw.aliases.len())?;
    check_len(&id, "words", raw.words.len())?;
    check_len(&id, "folders", raw.folders.len())?;
    check_len(&id, "kinds", raw.kinds.len())?;
    let aliases = dedup(
        raw.aliases
            .iter()
            .map(|a| alias(&id, a))
            .collect::<Result<_, _>>()?,
    );
    let words = dedup(
        raw.words
            .iter()
            .map(|w| word(&id, w))
            .collect::<Result<_, _>>()?,
    );
    let folders = dedup(
        raw.folders
            .iter()
            .map(|f| folder(&id, f))
            .collect::<Result<_, _>>()?,
    );
    let mut kinds = raw.kinds;
    kinds.sort_by_key(|k| k.value());
    kinds.dedup();
    let mut packages = BTreeMap::new();
    for (eco, list) in [
        (Ecosystem::Cargo, raw.packages.cargo),
        (Ecosystem::Pypi, raw.packages.pypi),
        (Ecosystem::Npm, raw.packages.npm),
    ] {
        check_len(&id, &format!("{} packages", eco.name()), list.len())?;
        let v = dedup(
            list.iter()
                .map(|p| package(&id, eco, p))
                .collect::<Result<_, _>>()?,
        );
        if !v.is_empty() {
            packages.insert(eco, v);
        }
    }
    Ok(Topic {
        id,
        title: title.trim().to_owned(),
        aliases,
        words,
        folders,
        kinds,
        packages,
    })
}

/// Parse one topic file, strictly. Ids must be unique within the file.
pub fn parse(text: &str) -> Result<Vec<Topic>, TopicError> {
    if text.len() > MAX_FILE_BYTES {
        return Err(TopicError(format!(
            "topic file is larger than {MAX_FILE_BYTES} bytes"
        )));
    }
    let raw: RawFile = toml::from_str(text).map_err(|e| {
        // The TOML error quotes the offending line; keep its first lines.
        let m = e.to_string();
        let m: Vec<&str> = m.lines().take(6).collect();
        TopicError(format!("topic file is not valid: {}", m.join(" | ")))
    })?;
    if raw.topic.len() > MAX_TOPICS {
        return Err(TopicError(format!(
            "topic file has more than {MAX_TOPICS} topics"
        )));
    }
    let mut out: Vec<Topic> = Vec::with_capacity(raw.topic.len());
    for t in raw.topic {
        let t = topic(t)?;
        if out.iter().any(|o| o.id == t.id) {
            return Err(bad(&t.id, "id given twice", &t.id));
        }
        out.push(t);
    }
    Ok(out)
}

impl TopicTable {
    /// The shipped table.
    pub fn shipped() -> TopicTable {
        // Checked by a test; a broken shipped file is a build defect.
        let topics = parse(SHIPPED).unwrap_or_default();
        TopicTable {
            topics: topics.into_iter().map(|t| (t, Source::Shipped)).collect(),
        }
    }

    /// The shipped table with a project's file applied: a topic with a
    /// shipped id replaces it in place, others are added at the end.
    pub fn with_project(text: &str) -> Result<TopicTable, TopicError> {
        let mut table = TopicTable::shipped();
        table.apply(parse(text)?);
        Ok(table)
    }

    /// Add or replace `topics` by id.
    pub fn apply(&mut self, topics: Vec<Topic>) {
        for t in topics {
            match self.topics.iter_mut().find(|(o, _)| o.id == t.id) {
                Some(slot) => *slot = (t, Source::Project),
                None => self.topics.push((t, Source::Project)),
            }
        }
    }

    /// The topic a user's text names: by id, title or alias, compared as
    /// a [`phrase`], a project's topics before shipped ones; then the same
    /// with a final `s` removed or added.
    pub fn find(&self, text: &str) -> Option<&Topic> {
        let p = phrase(text);
        if p.is_empty() {
            return None;
        }
        let names = |t: &Topic| {
            let mut v = vec![t.id.clone(), phrase(&t.title)];
            v.extend(t.aliases.iter().cloned());
            v
        };
        // A project's topics first: "ledger" in a project's file wins over
        // a shipped alias.
        let exact = |q: &str| {
            let of = |s: Source| self.topics.iter().filter(move |(_, x)| *x == s);
            of(Source::Project)
                .chain(of(Source::Shipped))
                .map(|(t, _)| t)
                .find(|t| names(t).iter().any(|n| n == q))
        };
        if let Some(t) = exact(&p) {
            return Some(t);
        }
        let other = match p.strip_suffix('s') {
            Some(s) if s.len() >= 2 => s.to_owned(),
            _ => format!("{p}s"),
        };
        exact(&other)
    }

    pub fn get(&self, id: &str) -> Option<&Topic> {
        self.topics.iter().map(|(t, _)| t).find(|t| t.id == id)
    }
}

/// A topic for a word the table does not know: the words of `text` as
/// identifier, comment and string words and as folder names, and `text`
/// itself as a package name in every ecosystem where it is one. `None`
/// when `text` has no word the index keeps.
pub fn fallback(text: &str) -> Option<Topic> {
    let p = phrase(text);
    let mut words = Vec::new();
    for t in atlas_core::text::tokens(&p) {
        if atlas_core::text::keep(t) && !words.iter().any(|w| w == t) {
            words.push(t.to_owned());
        }
        if words.len() == MAX_LIST {
            break;
        }
    }
    if words.is_empty() {
        return None;
    }
    let mut packages = BTreeMap::new();
    for eco in Ecosystem::ALL {
        if let Ok(n) = package("", eco, p.trim()) {
            packages.insert(eco, vec![n]);
        }
    }
    let title: String = p.chars().take(MAX_NAME_BYTES).collect();
    Some(Topic {
        id: String::new(),
        title,
        aliases: Vec::new(),
        folders: words.clone(),
        words,
        kinds: Vec::new(),
        packages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_table_parses_and_has_about_thirty_topics() {
        let t = parse(SHIPPED).expect("shipped table");
        assert!((28..=40).contains(&t.len()), "{} topics", t.len());
        for topic in &t {
            assert!(!topic.words.is_empty(), "{} has no words", topic.id);
        }
        let table = TopicTable::shipped();
        for q in ["database", "API", "tests", "config", "Databases", " db "] {
            assert!(table.find(q).is_some(), "{q}");
        }
        assert_eq!(table.find("api").unwrap().id, "api");
        assert_eq!(table.find("test").unwrap().id, "tests");
    }

    #[test]
    fn strict_parsing_reports_and_never_panics() {
        let err = |s: &str| parse(s).unwrap_err().0;
        assert!(err("[[topic]]\nid = \"a\"\nwrods = [\"x\"]\n").contains("not valid"));
        assert!(err("[[topic]]\nid = \"A b\"\n").contains("topic id"));
        assert!(err("[[topic]]\nid = \"a\"\nwords = [\"two words\"]\n").contains("a word"));
        assert!(err("[[topic]]\nid = \"a\"\nwords = [\"x\"]\n").contains("a word"));
        assert!(err("[[topic]]\nid = \"a\"\nfolders = [\"../etc\"]\n").contains("folder"));
        assert!(err("[[topic]]\nid = \"a\"\nfolders = [\"/etc\"]\n").contains("folder"));
        assert!(err("[[topic]]\nid = \"a\"\nfolders = [\"..\"]\n").contains("folder"));
        assert!(err("[[topic]]\nid = \"a\"\nfolders = [\"c:\"]\n").contains("folder"));
        assert!(err("[[topic]]\nid = \"a\"\nkinds = [\"wat\"]\n").contains("not valid"));
        assert!(
            err("[[topic]]\nid = \"a\"\n[topic.packages]\ngo = [\"x\"]\n").contains("not valid")
        );
        assert!(err("[[topic]]\nid = \"a\"\n[topic.packages]\nnpm = [\"../x\"]\n").contains("npm"));
        assert!(
            err("[[topic]]\nid = \"a\"\n[topic.packages]\ncargo = [\"@a/b\"]\n").contains("cargo")
        );
        assert!(err("[[topic]]\nid = \"a\"\n[[topic]]\nid = \"a\"\n").contains("twice"));
        assert!(err("not toml [").contains("not valid"));
        assert!(err(&" ".repeat(MAX_FILE_BYTES + 1)).contains("larger"));
        let many: String = (0..=MAX_LIST).map(|i| format!("\"w{i}\",")).collect();
        assert!(err(&format!("[[topic]]\nid = \"a\"\nwords = [{many}]\n")).contains("more than"));
        let topics: String = (0..=MAX_TOPICS)
            .map(|i| format!("[[topic]]\nid = \"t{i}\"\n"))
            .collect();
        assert!(err(&topics).contains("more than"));
        // Empty file: no topics.
        assert_eq!(parse("").unwrap(), Vec::new());
    }

    #[test]
    fn values_are_normalised() {
        let t = parse(
            "[[topic]]\nid = \"ledger\"\ntitle = \" Payments \"\naliases = [\"  The  Ledger \"]\n\
             words = [\"Ledger\", \"ledger\", \"Invoice\"]\nfolders = [\"Billing\"]\n\
             kinds = [\"data\", \"data\"]\n[topic.packages]\ncargo = [\"tokio-postgres\"]\n\
             npm = [\"@Stripe/stripe-js\"]\n",
        )
        .unwrap();
        let t = &t[0];
        assert_eq!(t.title, "Payments");
        assert_eq!(t.aliases, ["the ledger"]);
        assert_eq!(t.words, ["ledger", "invoice"]);
        assert_eq!(t.folders, ["billing"]);
        assert_eq!(t.kinds, [FileKind::Data]);
        assert_eq!(t.packages[&Ecosystem::Cargo], ["tokio_postgres"]);
        assert_eq!(t.packages[&Ecosystem::Npm], ["@stripe/stripe-js"]);
    }

    #[test]
    fn project_topics_override_by_id_and_add() {
        let shipped = TopicTable::shipped();
        let n = shipped.topics.len();
        let t = TopicTable::with_project(
            "[[topic]]\nid = \"database\"\nwords = [\"ledger\"]\n\
             [[topic]]\nid = \"payments-ledger\"\naliases = [\"ledger\"]\nwords = [\"ledger\"]\n",
        )
        .unwrap();
        assert_eq!(t.topics.len(), n + 1);
        let db = t.get("database").unwrap();
        assert_eq!(db.words, ["ledger"]);
        assert!(db.folders.is_empty());
        let pos = t.topics.iter().position(|(x, _)| x.id == "database");
        assert_eq!(
            pos,
            shipped.topics.iter().position(|(x, _)| x.id == "database")
        );
        assert_eq!(t.find("ledger").unwrap().id, "payments-ledger");
        assert_eq!(t.topics.last().unwrap().1, Source::Project);
        assert!(TopicTable::with_project("[[topic]]\nid = 3\n").is_err());
    }

    #[test]
    fn fallback_uses_the_words() {
        let t = fallback("  Ledger ").unwrap();
        assert_eq!(t.words, ["ledger"]);
        assert_eq!(t.folders, ["ledger"]);
        assert_eq!(t.packages[&Ecosystem::Npm], ["ledger"]);
        let t = fallback("sqlx").unwrap();
        assert_eq!(t.packages[&Ecosystem::Cargo], ["sqlx"]);
        let t = fallback("order book").unwrap();
        assert_eq!(t.words, ["order", "book"]);
        assert!(t.packages.is_empty());
        assert!(fallback("x").is_none());
        assert!(fallback("  ").is_none());
        assert!(fallback("!!").is_none());
    }
}
