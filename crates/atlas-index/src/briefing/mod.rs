//! The briefing and the first tour as data (story #366; SDD 11.1, 11.2;
//! decisions 0039 and 0040).
//!
//! [`briefing`] reads a graph store and returns, with no model and without
//! running anything in the repository:
//!
//! - the briefing rows (what this is, its parts, its front door, then the
//!   folded rows M2 data can fill), each saying what it was computed from,
//!   or what is missing when it has no data;
//! - a purpose line per unit (manifest description, else the first
//!   sentence of a README in its folder, else its shape);
//! - the repository's own big-picture documents;
//! - boundary sentences true by construction from file-level edges;
//! - the stops of the "Show me around" tour, at most six, each naming its
//!   camera target as nodes and the features it hands the user to; a stop
//!   with nothing to show is left out, and with none there is no tour.
//!
//! Text from the repository's own files (README paragraphs, manifest
//! descriptions) is a [`Quote`] with its path, never a sentence of Atlas's.
//! Every other sentence comes from a template in [`text`] filled with
//! values that each name the stored fact they came from. Author names and
//! emails are never read: who-to-ask rows are counts.
//!
//! The same store and the same files give the same bytes out: every list
//! is sorted by a stated key, and no clock is read (the 90-day window ends
//! at the newest stored commit).
//!
//! The store holds no file text, so the README and the manifests are read
//! from the indexed folder (`meta.root`) at query time: regular files only
//! (never through a symbolic link), at most [`MAX_READ_BYTES`] each, and
//! only UTF-8.

mod manifest;
mod readme;
pub mod text;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use atlas_core::{AtlasError, NodeFlags, NodeKind, RepoPath, Result};
use atlas_graph::query::EdgeFilter;
use atlas_graph::query::overview::{self, EntryKey, Overview};
use atlas_graph::schema::{SCHEMA_VERSION, meta_key};
use atlas_graph::{Graph, HistoryRow, Ix, Load, Store};
use serde::Serialize;

pub use readme::{MAX_QUOTE_BYTES, first_paragraph, first_sentence};
use text::{CountOf, NodeRef, Sentence, Source, Template, Value, say};

/// Bumped when the shape or the meaning of the output changes.
pub const BRIEFING_FORMAT: u32 = 1;

/// Largest README or manifest read, in bytes.
pub const MAX_READ_BYTES: u64 = 1 << 20;

/// Sentences in a row that lists places (landmarks, packages, hot places).
pub const ROW_ITEMS: usize = 5;

/// Boundary sentences kept.
pub const BOUNDARIES: usize = 5;

/// Nodes a tour stop lights at most.
pub const STOP_NODES: usize = 12;

/// Days in the "where the action is" window.
pub const ACTION_DAYS: i64 = 90;

/// The briefing rows, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    WhatThisIs,
    Parts,
    FrontDoor,
    Landmarks,
    OutsideWorld,
    WhereTheActionIs,
    WhoToAsk,
    WatchOut,
    BigPicture,
    Boundaries,
}

/// What a row was computed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// The README at the root.
    Readme,
    /// Stored nodes: files, units and folders.
    Nodes,
    /// Manifests read from the indexed folder.
    Manifests,
    /// Stored dependency edges.
    Edges,
    /// Stored git history.
    History,
}

/// Data a row or stop needed and did not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingKind {
    Files,
    Readme,
    FrontDoor,
    Edges,
    History,
    Git,
    Packages,
    Docs,
}

impl MissingKind {
    fn template(self) -> Template {
        match self {
            MissingKind::Files => Template::MissingFiles,
            MissingKind::Readme => Template::MissingReadme,
            MissingKind::FrontDoor => Template::MissingFrontDoor,
            MissingKind::Edges => Template::MissingEdges,
            MissingKind::History => Template::MissingHistory,
            MissingKind::Git => Template::MissingGit,
            MissingKind::Packages => Template::MissingPackages,
            MissingKind::Docs => Template::MissingDocs,
        }
    }
}

/// What is missing, and the sentence that says so.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Missing {
    pub what: MissingKind,
    pub sentence: Sentence,
}

impl Missing {
    fn of(what: MissingKind) -> Missing {
        Missing {
            what,
            sentence: say(what.template(), Vec::new()),
        }
    }
}

/// Text quoted from a file of the repository, as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Quote {
    /// The file it is quoted from.
    pub node: NodeRef,
    /// The manifest field, for a description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// 1-based first and last line, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<[u32; 2]>,
    pub text: String,
    /// The text was cut at [`MAX_QUOTE_BYTES`].
    pub cut: bool,
}

/// One briefing row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub kind: RowKind,
    pub from: Vec<Basis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<Quote>,
    pub sentences: Vec<Sentence>,
    /// The places the row flies to.
    pub nodes: Vec<NodeRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<Missing>,
}

impl Row {
    fn new(kind: RowKind, from: &[Basis]) -> Row {
        Row {
            kind,
            from: from.to_vec(),
            quote: None,
            sentences: Vec::new(),
            nodes: Vec::new(),
            missing: None,
        }
    }

    fn missing(mut self, what: MissingKind) -> Row {
        self.missing = Some(Missing::of(what));
        self
    }
}

/// Where a purpose line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PurposeFrom {
    /// The manifest's description (a quote).
    Manifest,
    /// The first sentence of a README in the unit's folder (a quote).
    Readme,
    /// The unit's language, kind and size (a sentence; the archetype of
    /// SDD 5.2 replaces it once archetypes are detected).
    Shape,
}

/// The purpose line of one unit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Purpose {
    pub node: NodeRef,
    pub from: PurposeFrom,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<Quote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sentence: Option<Sentence>,
}

/// A kind of big-picture document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    Architecture,
    Contributing,
    Decisions,
    DocsFolder,
}

/// A document or folder of the repository's own big picture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DocLink {
    pub kind: DocKind,
    pub node: NodeRef,
}

/// "Nothing in `x` depends on `y`", while files of `y` depend on `x`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Boundary {
    pub x: NodeRef,
    pub y: NodeRef,
    /// Files of `y` with a dependency edge (Likely or better) into `x`.
    pub files: u32,
    pub sentence: Sentence,
}

/// The six stops of the first tour (decision 0040).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    City,
    FrontDoor,
    OnePathThrough,
    Heart,
    OutsideWorld,
    WhereNext,
}

/// A feature a stop hands the user to (decision 0039).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "feature", rename_all = "snake_case")]
pub enum Handoff {
    /// The whole map.
    Map,
    /// The code panel at a file.
    Code { node: NodeRef },
    /// The reading order from a focus point (SDD 11.3).
    ReadingOrder { from: NodeRef },
    /// Blast radius of a file.
    BlastRadius { node: NodeRef },
    /// The search box, with a query when there is one.
    Search {
        #[serde(skip_serializing_if = "Option::is_none")]
        query: Option<String>,
    },
    /// The timeline (when history is stored).
    Timeline,
    /// Learning mode (SDD 11.7).
    LearningMode,
}

/// One tour stop. The camera target is nodes, not coordinates: the map
/// frames them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Stop {
    pub kind: StopKind,
    pub camera: Vec<NodeRef>,
    /// Nodes lit at this stop.
    pub focus: Vec<NodeRef>,
    pub sentences: Vec<Sentence>,
    pub handoff: Vec<Handoff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<Missing>,
}

/// Everything [`briefing`] returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Briefing {
    pub format: u32,
    /// Data the store does not hold, once each.
    pub missing: Vec<Missing>,
    /// The rows of the short form, in order: those of what this is, parts
    /// and front door that have data.
    pub short: Vec<RowKind>,
    pub rows: Vec<Row>,
    pub purposes: Vec<Purpose>,
    pub big_picture: Vec<DocLink>,
    pub boundaries: Vec<Boundary>,
    /// The tour stops in order; only those with something to show.
    pub tour: Vec<Stop>,
}

impl Briefing {
    /// The deterministic JSON form, pretty-printed, ending in a newline.
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("briefing serialises");
        s.push('\n');
        s
    }

    /// Every sentence in the output, rows, purposes, boundaries, stops and
    /// missing notes alike.
    pub fn sentences(&self) -> Vec<&Sentence> {
        let mut out: Vec<&Sentence> = self.missing.iter().map(|m| &m.sentence).collect();
        for r in &self.rows {
            out.extend(&r.sentences);
            out.extend(r.missing.as_ref().map(|m| &m.sentence));
        }
        out.extend(self.purposes.iter().filter_map(|p| p.sentence.as_ref()));
        out.extend(self.boundaries.iter().map(|b| &b.sentence));
        for s in &self.tour {
            out.extend(&s.sentences);
            out.extend(s.missing.as_ref().map(|m| &m.sentence));
        }
        out
    }

    /// Every quote in the output.
    pub fn quotes(&self) -> Vec<&Quote> {
        let mut out: Vec<&Quote> = self.rows.iter().filter_map(|r| r.quote.as_ref()).collect();
        out.extend(self.purposes.iter().filter_map(|p| p.quote.as_ref()));
        out
    }
}

/// The history the briefing sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryInput {
    /// History was never stored for this index.
    NotStored,
    /// The folder has no git history (`history_state = none`).
    NoGit,
    /// The stored rows.
    Rows(Vec<HistoryRow>),
}

/// What [`build_briefing`] reads.
pub struct BriefingInputs<'a> {
    /// The structure graph with its file-level edges.
    pub graph: &'a Graph,
    /// The text of a file of the repository, or `None`. Only called for
    /// READMEs and manifests that are not symbolic links.
    pub read: &'a dyn Fn(&RepoPath) -> Option<String>,
    pub history: &'a HistoryInput,
}

/// The text of a regular file of at most [`MAX_READ_BYTES`], if UTF-8.
pub fn read_text(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_READ_BYTES {
        return None;
    }
    String::from_utf8(std::fs::read(path).ok()?).ok()
}

/// `Ok` when `path` is a folder to index; otherwise an
/// [`AtlasError::Invalid`] that says why, for a one-line message (#579).
pub fn check_folder(path: &Path) -> Result<()> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(AtlasError::Invalid(format!(
            "{}: not a folder",
            path.display()
        ))),
        Err(e) => Err(AtlasError::Invalid(format!("{}: {e}", path.display()))),
    }
}

/// Open a stored index for the briefing, read-only. A missing path, a
/// path that is not a regular file, a file that is not a graph store and a
/// store of another schema version are each an [`AtlasError::Invalid`]
/// that says why (#579); a store that cannot be read for another reason
/// (locked, no permission) is that error, not bad input.
pub fn open_store(path: &Path) -> Result<Store> {
    let bad = |why: String| AtlasError::Invalid(format!("{}: {why}", path.display()));
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => {}
        Ok(_) => return Err(bad("not a file".into())),
        Err(e) => return Err(bad(e.to_string())),
    }
    // A file that is not SQLite, or SQLite with no meta table, is not an
    // index; any other error (locked, unreadable) passes through as is.
    let mut head = [0u8; 16];
    let read = std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .map_err(|e| AtlasError::io_at(path, &e))?;
    if head[..read] != b"SQLite format 3\0"[..read] {
        return Err(bad("not an Atlas index".into()));
    }
    let store = Store::open_read_only(path)?;
    let version = match store.meta(meta_key::SCHEMA_VERSION) {
        Ok(v) => v,
        Err(e) if e.to_string().contains("no such table") => {
            return Err(bad("not an Atlas index".into()));
        }
        Err(e) => return Err(e),
    };
    if version.as_deref() != Some(SCHEMA_VERSION.to_string().as_str()) {
        return Err(bad(format!(
            "an index of schema version {}, expected {SCHEMA_VERSION}",
            version.as_deref().unwrap_or("none")
        )));
    }
    Ok(store)
}

/// The briefing of a stored index. Reads the structure and edges, the
/// history when stored, and the README and manifests from `meta.root`.
pub fn briefing(store: &Store) -> Result<Briefing> {
    let graph = Graph::load(store, Load::Structure)?;
    let root: Option<PathBuf> = store.meta(meta_key::ROOT)?.map(PathBuf::from);
    let history = match store.meta(meta_key::HISTORY_STATE)?.as_deref() {
        None => HistoryInput::NotStored,
        Some("none") => HistoryInput::NoGit,
        Some(_) => {
            let mut rows = Vec::new();
            store.for_each_history(|r| rows.push(r))?;
            rows.sort_unstable();
            HistoryInput::Rows(rows)
        }
    };
    let read = |p: &RepoPath| root.as_deref().and_then(|r| read_text(&p.to_os(r)));
    Ok(build_briefing(&BriefingInputs {
        graph: &graph,
        read: &read,
        history: &history,
    }))
}

/// The briefing from loaded inputs.
pub fn build_briefing(inputs: &BriefingInputs<'_>) -> Briefing {
    let cx = Cx::new(inputs);
    let mut missing = Vec::new();
    if !cx.ov.edges {
        missing.push(Missing::of(MissingKind::Edges));
    }
    match inputs.history {
        HistoryInput::NotStored => missing.push(Missing::of(MissingKind::History)),
        HistoryInput::NoGit => missing.push(Missing::of(MissingKind::Git)),
        HistoryInput::Rows(_) => {}
    }
    let packages = cx.packages();
    let rows = vec![
        cx.what_this_is(),
        cx.parts(),
        cx.front_door_row(),
        cx.landmarks_row(),
        cx.outside_world_row(&packages),
        cx.action_row(),
        cx.who_row(),
        cx.watch_out_row(),
        cx.big_picture_row(),
        cx.boundaries_row(),
    ];
    let short = rows
        .iter()
        .filter(|r| {
            matches!(
                r.kind,
                RowKind::WhatThisIs | RowKind::Parts | RowKind::FrontDoor
            ) && r.missing.is_none()
        })
        .map(|r| r.kind)
        .collect();
    Briefing {
        format: BRIEFING_FORMAT,
        missing,
        short,
        rows,
        purposes: cx.purposes(),
        big_picture: cx.docs(),
        boundaries: cx.boundaries(),
        tour: cx.tour(&packages),
    }
}

/// A program or library target found in a manifest.
#[derive(Clone, Debug)]
struct Entry {
    unit: Ix,
    file: Ix,
    manifest: Ix,
    name: String,
    rule: manifest::TargetRule,
}

impl Entry {
    fn key(&self) -> EntryKey {
        EntryKey {
            unit: self.unit,
            file: self.file,
            program: self.rule.is_program(),
        }
    }
}

/// What one unit's manifest gave.
struct UnitFacts {
    unit: Ix,
    manifest: Ix,
    kind: manifest::Kind,
    facts: manifest::Facts,
}

/// Outside packages by the units declaring them.
struct Packages {
    /// All units of the repository.
    units: u32,
    /// Package name, the manifests declaring it; most declared first, then
    /// by name.
    ranked: Vec<(String, Vec<Ix>)>,
}

/// Shared lookups for one briefing.
struct Cx<'a> {
    g: &'a Graph,
    read: &'a dyn Fn(&RepoPath) -> Option<String>,
    history: &'a HistoryInput,
    /// Containment, languages, reach, cycles and boundaries.
    ov: Overview,
    /// Live files by path.
    by_path: HashMap<&'a [u8], Ix>,
    /// Live files by path ascending, made when first needed.
    sorted: std::cell::OnceCell<Vec<Ix>>,
    unit_facts: Vec<UnitFacts>,
    filter: EdgeFilter,
    entries: Vec<Entry>,
    /// The best README per folder path.
    readmes: HashMap<&'a [u8], (u8, Ix)>,
}

fn pct(n: u64, total: u64) -> u64 {
    (n * 100 + total / 2).checked_div(total).unwrap_or(0)
}

/// `YYYY-MM-DD` (UTC) of a time in seconds since the epoch.
pub fn utc_date(secs: i64) -> String {
    // Days to civil date (proleptic Gregorian), after H. Hinnant's
    // published algorithm.
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn count(of: CountOf, scope: Option<NodeRef>) -> Source {
    Source::Count { of, scope }
}

impl<'a> Cx<'a> {
    fn new(inputs: &BriefingInputs<'a>) -> Cx<'a> {
        let g = inputs.graph;
        let filter = EdgeFilter::dependencies();
        let ov = overview::overview(g, &filter, BOUNDARIES);
        let files = &ov.files;
        let by_path = files.iter().map(|&f| (g.path(f), f)).collect();
        // The best README of each folder.
        let mut readmes: HashMap<&'a [u8], (u8, Ix)> = HashMap::new();
        for &f in files {
            let p = g.path(f);
            let (dir, name) = match p.iter().rposition(|&b| b == b'/') {
                Some(i) => (&p[..i], &p[i + 1..]),
                None => (&p[..0], p),
            };
            if let Some(rank) = readme::readme_rank(name) {
                let best = readmes.entry(dir).or_insert((rank, f));
                if (rank, p) < (best.0, g.path(best.1)) {
                    *best = (rank, f);
                }
            }
        }
        let mut cx = Cx {
            g,
            read: inputs.read,
            history: inputs.history,
            by_path,
            sorted: std::cell::OnceCell::new(),
            unit_facts: Vec::new(),
            filter,
            entries: Vec::new(),
            readmes,
            ov,
        };
        cx.unit_facts = cx.read_unit_facts();
        cx.entries = cx.find_entries();
        cx
    }

    fn nref(&self, n: Ix) -> NodeRef {
        NodeRef {
            id: self.g.id(n),
            path: String::from_utf8_lossy(self.g.path(n)).into_owned(),
        }
    }

    /// A node's name for a sentence: its path, or its name at the root.
    fn place(&self, n: Ix) -> String {
        let p = self.g.path(n);
        if p.is_empty() {
            self.g.name(n).to_string()
        } else {
            String::from_utf8_lossy(p).into_owned()
        }
    }

    fn node_value(&self, name: &'static str, n: Ix) -> Value {
        Value::new(name, self.place(n), Source::Node { node: self.nref(n) })
    }

    /// The live file at `dir/rel`.
    fn file_at(&self, dir: &[u8], rel: &str) -> Option<Ix> {
        let mut p = dir.to_vec();
        if !p.is_empty() {
            p.push(b'/');
        }
        p.extend_from_slice(rel.as_bytes());
        self.by_path.get(p.as_slice()).copied()
    }

    /// The text of a stored file, unless it is a symbolic link.
    fn text_of(&self, f: Ix) -> Option<String> {
        if self.g.flags(f).contains(NodeFlags::SYMLINK) {
            return None;
        }
        let path = RepoPath::from_bytes(self.g.path(f).to_vec()).ok()?;
        (self.read)(&path)
    }

    fn read_unit_facts(&self) -> Vec<UnitFacts> {
        let mut out = Vec::new();
        for &u in &self.ov.units {
            let dir = self.g.path(u);
            let found = manifest::MANIFESTS.iter().find_map(|name| {
                let f = self.file_at(dir, name)?;
                Some((f, manifest::Kind::of_name(name.as_bytes())?))
            });
            let Some((m, kind)) = found else { continue };
            let Some(text) = self.text_of(m) else {
                continue;
            };
            let exists = |rel: &str| self.file_at(dir, rel).is_some();
            let mut facts = manifest::read(kind, &text, &exists);
            if kind == manifest::Kind::Go {
                let prefix_len = if dir.is_empty() { 0 } else { dir.len() + 1 };
                let rels: Vec<String> = self
                    .files_under_dir(dir)
                    .map(|f| String::from_utf8_lossy(&self.g.path(f)[prefix_len..]).into_owned())
                    .collect();
                facts
                    .targets
                    .extend(manifest::go_cmd_targets(rels.iter().map(String::as_str)));
            }
            out.push(UnitFacts {
                unit: u,
                manifest: m,
                kind,
                facts,
            });
        }
        out
    }

    /// Live files whose path is under `dir`, by path.
    fn files_under_dir(&self, dir: &[u8]) -> impl Iterator<Item = Ix> + '_ {
        let dir = dir.to_vec();
        let sorted = self.sorted.get_or_init(|| {
            let mut v = self.ov.files.clone();
            v.sort_unstable_by(|a, b| self.g.path(*a).cmp(self.g.path(*b)));
            v
        });
        let start = sorted.partition_point(|&f| self.g.path(f) < dir.as_slice());
        sorted[start..]
            .iter()
            .copied()
            .take_while({
                let dir = dir.clone();
                move |&f| self.g.path(f).starts_with(&dir)
            })
            .filter(move |&f| dir.is_empty() || self.g.path(f).get(dir.len()) == Some(&b'/'))
    }

    fn find_entries(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = Vec::new();
        for uf in &self.unit_facts {
            let dir = self.g.path(uf.unit);
            for t in &uf.facts.targets {
                let Some(file) = t.candidates.iter().find_map(|c| self.file_at(dir, c)) else {
                    continue;
                };
                if out.iter().any(|e| e.file == file) {
                    continue;
                }
                out.push(Entry {
                    unit: uf.unit,
                    file,
                    manifest: uf.manifest,
                    name: t.name.clone(),
                    rule: t.rule,
                });
            }
        }
        out.sort_by(|a, b| overview::entry_order(self.g, &self.ov, &a.key(), &b.key()));
        out
    }

    fn entry_sentence(&self, e: &Entry, library: bool) -> Sentence {
        let mref = self.nref(e.manifest);
        let rule = format!("{} in {}", e.rule.field(), self.place(e.manifest));
        say(
            if library {
                Template::FrontDoorLibrary
            } else {
                Template::FrontDoorProgram
            },
            vec![
                Value::new(
                    "name",
                    e.name.clone(),
                    Source::Manifest {
                        node: mref.clone(),
                        field: "name".into(),
                    },
                ),
                self.node_value("path", e.file),
                Value::new(
                    "rule",
                    rule,
                    Source::Manifest {
                        node: mref,
                        field: e.rule.field().into(),
                    },
                ),
            ],
        )
    }

    /// The README at the root, best name first.
    fn root_readme(&self) -> Option<Ix> {
        self.readme_in(b"")
    }

    /// The best README directly in folder `dir`.
    fn readme_in(&self, dir: &[u8]) -> Option<Ix> {
        self.readmes.get(dir).map(|&(_, f)| f)
    }

    fn what_this_is(&self) -> Row {
        let row = Row::new(RowKind::WhatThisIs, &[Basis::Readme]);
        let Some(f) = self.root_readme() else {
            return row.missing(MissingKind::Readme);
        };
        let Some(p) = self.text_of(f).as_deref().and_then(first_paragraph) else {
            return row.missing(MissingKind::Readme);
        };
        let (text, cut) = readme::clip(&p.text, MAX_QUOTE_BYTES);
        Row {
            quote: Some(Quote {
                node: self.nref(f),
                field: None,
                lines: Some([p.start_line, p.end_line]),
                text,
                cut,
            }),
            nodes: vec![self.nref(f)],
            ..row
        }
    }

    /// The most common language of unit `scope`'s own files, or of the
    /// whole repository when `None`.
    fn top_language(&self, scope: Option<Ix>) -> Option<(&'static str, u64, u64)> {
        overview::top_language(match scope {
            None => &self.ov.langs,
            Some(u) => self.ov.unit_langs.get(&u)?,
        })
    }

    /// The unit words of the repository's units: one manifest kind's words
    /// when every unit has that kind, else `unit`.
    fn unit_word(&self, n: usize) -> &'static str {
        let kinds: BTreeSet<(&str, &str)> = self
            .unit_facts
            .iter()
            .map(|u| u.kind.unit_words())
            .collect();
        let (one, many) = if kinds.len() == 1 && self.unit_facts.len() == self.ov.units.len() {
            *kinds.iter().next().expect("one kind")
        } else {
            ("unit", "units")
        };
        if n == 1 { one } else { many }
    }

    fn parts(&self) -> Row {
        let mut row = Row::new(RowKind::Parts, &[Basis::Nodes, Basis::Manifests]);
        if self.ov.files.is_empty() {
            return row.missing(MissingKind::Files);
        }
        let files = Value::new(
            "files",
            self.ov.files.len().to_string(),
            count(CountOf::Files, None),
        );
        row.sentences.push(if self.ov.units.is_empty() {
            say(Template::PartsNoUnits, vec![files])
        } else {
            say(
                Template::PartsUnits,
                vec![
                    files,
                    Value::new(
                        "units",
                        self.ov.units.len().to_string(),
                        count(CountOf::Units, None),
                    ),
                    Value::new(
                        "unit_word",
                        self.unit_word(self.ov.units.len()),
                        Source::ManifestKinds { scope: None },
                    ),
                ],
            )
        });
        if let Some((lang, n, total)) = self.top_language(None) {
            let share = pct(n, total);
            row.sentences.push(say(
                if n * 2 > total {
                    Template::LanguageMost
                } else {
                    Template::LanguageLargest
                },
                vec![
                    Value::new("lang", lang, Source::Language),
                    Value::new(
                        "share",
                        share.to_string(),
                        count(CountOf::LanguageShare, None),
                    ),
                ],
            ));
        }
        row.nodes = self.ov.units.iter().map(|&u| self.nref(u)).collect();
        row
    }

    fn front_door_row(&self) -> Row {
        let mut row = Row::new(RowKind::FrontDoor, &[Basis::Manifests, Basis::Nodes]);
        let Some(first) = self.entries.first() else {
            return row.missing(MissingKind::FrontDoor);
        };
        // The first entry, and up to two more of the same class (a test or
        // example target, a program or a library).
        let class = |e: &Entry| {
            (
                overview::is_aux_entry(self.g, &e.key()),
                e.rule.is_program(),
            )
        };
        row.sentences = self
            .entries
            .iter()
            .take_while(|e| class(e) == class(first))
            .take(3)
            .map(|e| self.entry_sentence(e, !e.rule.is_program()))
            .collect();
        row.nodes = self
            .entries
            .iter()
            .take(10)
            .map(|e| self.nref(e.file))
            .collect();
        row
    }

    fn landmark_sentence(&self, f: Ix) -> Sentence {
        say(
            Template::Landmark,
            vec![
                Value::new(
                    "count",
                    self.ov.reach[f as usize].to_string(),
                    count(CountOf::Dependants, Some(self.nref(f))),
                ),
                self.node_value("path", f),
            ],
        )
    }

    fn landmarks_row(&self) -> Row {
        let mut row = Row::new(RowKind::Landmarks, &[Basis::Edges]);
        if !self.ov.edges {
            return row.missing(MissingKind::Edges);
        }
        row.sentences = self
            .ov
            .landmarks
            .iter()
            .take(ROW_ITEMS)
            .map(|&f| self.landmark_sentence(f))
            .collect();
        row.nodes = self.ov.landmarks.iter().map(|&f| self.nref(f)).collect();
        row
    }

    fn packages(&self) -> Packages {
        let local: BTreeSet<String> = self
            .unit_facts
            .iter()
            .filter_map(|u| u.facts.name.clone())
            .chain(self.ov.units.iter().map(|&u| self.g.name(u).to_string()))
            .collect();
        let mut by: BTreeMap<&str, Vec<Ix>> = BTreeMap::new();
        for u in &self.unit_facts {
            for d in &u.facts.dependencies {
                if !local.contains(d) {
                    by.entry(d).or_default().push(u.manifest);
                }
            }
        }
        let mut ranked: Vec<(String, Vec<Ix>)> = by
            .into_iter()
            .map(|(k, mut v)| {
                v.sort_unstable_by(|a, b| self.g.path(*a).cmp(self.g.path(*b)));
                v.dedup();
                (k.to_string(), v)
            })
            .collect();
        // Stable: equal counts stay in name order.
        ranked.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
        Packages {
            units: self.ov.units.len() as u32,
            ranked,
        }
    }

    fn package_sentence(&self, p: &Packages, name: &str, by: &[Ix]) -> Sentence {
        say(
            Template::PackageUse,
            vec![
                Value::new(
                    "package",
                    name,
                    Source::Manifest {
                        node: self.nref(by[0]),
                        field: "dependencies".into(),
                    },
                ),
                Value::new(
                    "units",
                    by.len().to_string(),
                    count(CountOf::DeclaringUnits, None),
                ),
                Value::new("total", p.units.to_string(), count(CountOf::Units, None)),
            ],
        )
    }

    fn outside_world_row(&self, p: &Packages) -> Row {
        let mut row = Row::new(RowKind::OutsideWorld, &[Basis::Manifests]);
        if p.ranked.is_empty() {
            return row.missing(MissingKind::Packages);
        }
        row.sentences.push(say(
            Template::PackagesDeclared,
            vec![Value::new(
                "count",
                p.ranked.len().to_string(),
                count(CountOf::DeclaredPackages, None),
            )],
        ));
        let mut nodes = BTreeSet::new();
        for (name, by) in p.ranked.iter().take(ROW_ITEMS) {
            row.sentences.push(self.package_sentence(p, name, by));
            nodes.extend(by.iter().map(|&m| self.nref(m)));
        }
        row.nodes = nodes.into_iter().collect();
        row
    }

    /// History rows of live files, or the missing note.
    fn history_rows(&self) -> std::result::Result<Vec<(Ix, &HistoryRow)>, MissingKind> {
        match self.history {
            HistoryInput::NotStored => Err(MissingKind::History),
            HistoryInput::NoGit => Err(MissingKind::Git),
            HistoryInput::Rows(rows) => Ok(rows
                .iter()
                .filter_map(|r| {
                    let f = self.g.ix(r.file)?;
                    (self.g.kind(f) == NodeKind::File && self.g.is_live(f)).then_some((f, r))
                })
                .collect()),
        }
    }

    fn action_row(&self) -> Row {
        let mut row = Row::new(RowKind::WhereTheActionIs, &[Basis::History]);
        let rows = match self.history_rows() {
            Ok(r) => r,
            Err(m) => return row.missing(m),
        };
        let Some(end) = rows.iter().map(|(_, r)| r.commit_time).max() else {
            return row;
        };
        let since = end - ACTION_DAYS * 86_400;
        let mut by: HashMap<Ix, u32> = HashMap::new();
        for (f, r) in &rows {
            if r.commit_time >= since {
                *by.entry(self.g.parent(*f).unwrap_or(*f)).or_default() += 1;
            }
        }
        let mut top: Vec<(Ix, u32)> = by.into_iter().collect();
        top.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(self.g.path(a.0).cmp(self.g.path(b.0))));
        let date = utc_date(end);
        let window = Source::History { since, until: end };
        for &(place, n) in top.iter().take(ROW_ITEMS.min(3)) {
            row.sentences.push(say(
                Template::ActionPlace,
                vec![
                    self.node_value("place", place),
                    Value::new(
                        "changes",
                        n.to_string(),
                        count(CountOf::FileChanges, Some(self.nref(place))),
                    ),
                    Value::new("date", date.clone(), window.clone()),
                ],
            ));
            row.nodes.push(self.nref(place));
        }
        row
    }

    fn who_row(&self) -> Row {
        let mut row = Row::new(RowKind::WhoToAsk, &[Basis::History]);
        let rows = match self.history_rows() {
            Ok(r) => r,
            Err(m) => return row.missing(m),
        };
        if rows.is_empty() {
            return row;
        }
        let all: BTreeSet<u32> = rows.iter().map(|(_, r)| r.author).collect();
        row.sentences.push(say(
            Template::AuthorsAll,
            vec![Value::new(
                "authors",
                all.len().to_string(),
                count(CountOf::Authors, None),
            )],
        ));
        let mut by: HashMap<Ix, BTreeMap<u32, u32>> = HashMap::new();
        for (f, r) in &rows {
            *by.entry(self.ov.area[*f as usize])
                .or_default()
                .entry(r.author)
                .or_default() += 1;
        }
        let mut top: Vec<(Ix, u32, usize, u32)> = by
            .into_iter()
            .map(|(d, a)| {
                let total: u32 = a.values().sum();
                let most = a.values().copied().max().unwrap_or(0);
                (d, total, a.len(), most)
            })
            .collect();
        top.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(self.g.path(a.0).cmp(self.g.path(b.0))));
        for &(d, total, authors, most) in top.iter().take(3) {
            let scope = Some(self.nref(d));
            row.sentences.push(say(
                Template::AuthorsPlace,
                vec![
                    self.node_value("place", d),
                    Value::new(
                        "authors",
                        authors.to_string(),
                        count(CountOf::Authors, scope.clone()),
                    ),
                    Value::new(
                        "share",
                        pct(u64::from(most), u64::from(total)).to_string(),
                        count(CountOf::TopAuthorShare, scope),
                    ),
                ],
            ));
            row.nodes.push(self.nref(d));
        }
        row
    }

    fn watch_out_row(&self) -> Row {
        let mut row = Row::new(RowKind::WatchOut, &[Basis::Edges]);
        if !self.ov.edges {
            return row.missing(MissingKind::Edges);
        }
        let found = &self.ov.cycles;
        if found.is_empty() {
            row.sentences.push(say(Template::NoCycles, Vec::new()));
            return row;
        }
        for c in found.iter().take(3) {
            let size = Value::new(
                "size",
                c.size().to_string(),
                count(CountOf::CycleMembers, Some(self.nref(c.members[0]))),
            );
            // Named by the deepest container holding it, unless that is the
            // whole repository and the loop spans several parts of it.
            let areas: BTreeSet<Ix> = c
                .members
                .iter()
                .map(|&m| self.ov.area[m as usize])
                .collect();
            let common = overview::common_container(self.g, &c.members);
            let whole =
                common.is_none_or(|p| self.g.parent(p).is_none() && self.g.path(p).is_empty());
            row.sentences.push(match common {
                Some(place) if !(whole && areas.len() > 1) => say(
                    Template::CycleIn,
                    vec![size, self.node_value("place", place)],
                ),
                _ => say(
                    Template::CycleAcross,
                    vec![
                        size,
                        Value::new(
                            "parts",
                            areas.len().to_string(),
                            count(CountOf::Areas, Some(self.nref(c.members[0]))),
                        ),
                    ],
                ),
            });
        }
        row.nodes = found[0].loop_path.iter().map(|&m| self.nref(m)).collect();
        row
    }

    fn docs(&self) -> Vec<DocLink> {
        let mut out: Vec<(DocKind, usize, Ix)> = Vec::new();
        for n in self.g.nodes() {
            let p = self.g.path(n);
            let depth = p.iter().filter(|&&b| b == b'/').count();
            let name = self.g.name(n).to_ascii_lowercase();
            let stem = name.split('.').next().unwrap_or("");
            let kind = match self.g.kind(n) {
                NodeKind::File => {
                    let ext_ok = matches!(
                        name.rsplit_once('.').map(|(_, e)| e),
                        None | Some("md" | "rst" | "txt" | "adoc" | "markdown")
                    );
                    match stem {
                        "architecture" if ext_ok && depth <= 2 => DocKind::Architecture,
                        "contributing" if ext_ok && depth <= 1 => DocKind::Contributing,
                        _ => continue,
                    }
                }
                NodeKind::Module => match name.as_str() {
                    "adr"
                    | "adrs"
                    | "decisions"
                    | "decision-records"
                    | "architecture-decisions"
                        if depth <= 3 =>
                    {
                        DocKind::Decisions
                    }
                    "docs" | "doc" | "documentation" if depth <= 1 => DocKind::DocsFolder,
                    _ => continue,
                },
                _ => continue,
            };
            out.push((kind, depth, n));
        }
        out.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(self.g.path(a.2).cmp(self.g.path(b.2)))
        });
        out.truncate(12);
        out.into_iter()
            .map(|(kind, _, n)| DocLink {
                kind,
                node: self.nref(n),
            })
            .collect()
    }

    fn big_picture_row(&self) -> Row {
        let mut row = Row::new(RowKind::BigPicture, &[Basis::Nodes]);
        let docs = self.docs();
        if docs.is_empty() {
            return row.missing(MissingKind::Docs);
        }
        for d in &docs {
            let n = self.g.ix(d.node.id).expect("a live node");
            row.sentences.push(say(
                match d.kind {
                    DocKind::Architecture => Template::DocArchitecture,
                    DocKind::Contributing => Template::DocContributing,
                    DocKind::Decisions => Template::DocDecisions,
                    DocKind::DocsFolder => Template::DocFolder,
                },
                vec![self.node_value("path", n)],
            ));
            row.nodes.push(d.node.clone());
        }
        row
    }

    fn boundaries(&self) -> Vec<Boundary> {
        self.ov
            .boundaries
            .iter()
            .map(|&(x, y, files)| Boundary {
                x: self.nref(x),
                y: self.nref(y),
                files,
                sentence: say(
                    Template::Boundary,
                    vec![
                        self.node_value("x", x),
                        self.node_value("y", y),
                        Value::new(
                            "files",
                            files.to_string(),
                            count(CountOf::BoundaryFiles, Some(self.nref(y))),
                        ),
                    ],
                ),
            })
            .collect()
    }

    fn boundaries_row(&self) -> Row {
        let mut row = Row::new(RowKind::Boundaries, &[Basis::Edges]);
        if !self.ov.edges {
            return row.missing(MissingKind::Edges);
        }
        let b = self.boundaries();
        if b.is_empty() {
            row.sentences.push(say(Template::NoBoundaries, Vec::new()));
        }
        for x in b {
            row.nodes.push(x.x.clone());
            row.nodes.push(x.y.clone());
            row.sentences.push(x.sentence);
        }
        row
    }

    fn purposes(&self) -> Vec<Purpose> {
        self.ov.units.iter().map(|&u| self.purpose(u)).collect()
    }

    fn purpose(&self, u: Ix) -> Purpose {
        let node = self.nref(u);
        let facts = self.unit_facts.iter().find(|f| f.unit == u);
        if let Some(uf) = facts
            && let Some((desc, field)) = &uf.facts.description
        {
            let lines = self.text_of(uf.manifest).and_then(|t| {
                let key = field.rsplit('.').next().unwrap_or(field);
                t.lines()
                    .position(|l| {
                        let l = l.trim_start().trim_start_matches('"');
                        l.starts_with(key)
                            && l[key.len()..]
                                .trim_start_matches('"')
                                .trim_start()
                                .starts_with(['=', ':'])
                    })
                    .map(|i| [i as u32 + 1, i as u32 + 1])
            });
            return Purpose {
                node,
                from: PurposeFrom::Manifest,
                quote: Some(Quote {
                    node: self.nref(uf.manifest),
                    field: Some((*field).to_string()),
                    lines,
                    text: readme::clip(desc, MAX_QUOTE_BYTES).0,
                    cut: desc.len() > MAX_QUOTE_BYTES,
                }),
                sentence: None,
            };
        }
        if let Some(f) = self.readme_in(self.g.path(u))
            && let Some(p) = self.text_of(f).as_deref().and_then(first_paragraph)
        {
            let s = first_sentence(&p.text);
            // The line the sentence ends on: lines were joined by one space.
            let mut end = p.start_line;
            let mut at = 0usize;
            if let Some(t) = self.text_of(f) {
                for l in t
                    .lines()
                    .skip(p.start_line as usize - 1)
                    .take((p.end_line - p.start_line + 1) as usize)
                {
                    at += l.trim().len() + 1;
                    if at > s.len() {
                        break;
                    }
                    end += 1;
                }
            }
            let (text, cut) = readme::clip(s, MAX_QUOTE_BYTES);
            return Purpose {
                node,
                from: PurposeFrom::Readme,
                quote: Some(Quote {
                    node: self.nref(f),
                    field: None,
                    lines: Some([p.start_line, end.min(p.end_line)]),
                    text,
                    cut,
                }),
                sentence: None,
            };
        }
        let word = facts.map_or("unit", |f| f.kind.unit_words().0);
        let files = Value::new(
            "files",
            self.ov.file_count[u as usize].to_string(),
            count(CountOf::Files, Some(node.clone())),
        );
        let unit_word = Value::new(
            "unit_word",
            word,
            Source::ManifestKinds {
                scope: Some(node.clone()),
            },
        );
        let sentence = match self.top_language(Some(u)) {
            Some((lang, _, _)) => say(
                Template::PurposeShape,
                vec![Value::new("lang", lang, Source::Language), unit_word, files],
            ),
            None => say(Template::PurposeShapeNoCode, vec![unit_word, files]),
        };
        Purpose {
            node,
            from: PurposeFrom::Shape,
            quote: None,
            sentence: Some(sentence),
        }
    }

    fn tour(&self, packages: &Packages) -> Vec<Stop> {
        let stop = |kind: StopKind| Stop {
            kind,
            camera: Vec::new(),
            focus: Vec::new(),
            sentences: Vec::new(),
            handoff: Vec::new(),
            missing: None,
        };
        let entry = self.entries.first();

        // 1. The city.
        let mut city = stop(StopKind::City);
        let districts = overview::districts(self.g, &self.ov);
        city.camera = districts.iter().map(|&d| self.nref(d)).collect();
        city.focus = city.camera.iter().take(STOP_NODES).cloned().collect();
        // One district holding units (a workspace at the root): the city is
        // its outermost units.
        let inner: Vec<Ix> = match districts.as_slice() {
            [d] => overview::inner_units(self.g, &self.ov, *d),
            _ => Vec::new(),
        };
        if let (Some(&d), Some(&first)) = (districts.first(), inner.first()) {
            city.focus = inner
                .iter()
                .take(STOP_NODES)
                .map(|&u| self.nref(u))
                .collect();
            city.sentences.push(say(
                Template::StopCityUnits,
                vec![
                    self.node_value("district", d),
                    Value::new(
                        "count",
                        inner.len().to_string(),
                        count(CountOf::Units, Some(self.nref(d))),
                    ),
                    self.node_value("first", first),
                    Value::new(
                        "files",
                        self.ov.file_count[first as usize].to_string(),
                        count(CountOf::Files, Some(self.nref(first))),
                    ),
                ],
            ));
        } else if let Some(&first) = districts.first() {
            city.sentences.push(say(
                Template::StopCity,
                vec![
                    Value::new(
                        "count",
                        districts.len().to_string(),
                        count(CountOf::Districts, None),
                    ),
                    self.node_value("first", first),
                    Value::new(
                        "files",
                        self.ov.file_count[first as usize].to_string(),
                        count(CountOf::Files, Some(self.nref(first))),
                    ),
                ],
            ));
        } else if self.ov.files.is_empty() {
            city.missing = Some(Missing::of(MissingKind::Files));
        } else {
            // Files only at the root, no district (#579): the city is those
            // files, said as the parts row says them.
            let mut top: Vec<Ix> = self
                .g
                .roots()
                .filter(|&r| self.g.is_live(r) && self.g.kind(r) == NodeKind::File)
                .collect();
            top.sort_unstable_by(|a, b| self.g.path(*a).cmp(self.g.path(*b)));
            city.camera = top.iter().map(|&f| self.nref(f)).collect();
            city.focus = city.camera.iter().take(STOP_NODES).cloned().collect();
            city.sentences
                .extend(self.parts().sentences.into_iter().take(1));
        }
        city.handoff.push(Handoff::Map);

        // 2. The front door.
        let mut door = stop(StopKind::FrontDoor);
        match entry {
            Some(e) => {
                door.camera = vec![self.nref(e.file)];
                door.focus = door.camera.clone();
                door.sentences
                    .push(self.entry_sentence(e, !e.rule.is_program()));
                door.handoff = vec![
                    Handoff::Code {
                        node: self.nref(e.file),
                    },
                    Handoff::ReadingOrder {
                        from: self.nref(e.file),
                    },
                ];
            }
            None => door.missing = Some(Missing::of(MissingKind::FrontDoor)),
        }

        // 3. One path through: the front door's direct dependencies, until
        // flows exist (M3).
        let mut path = stop(StopKind::OnePathThrough);
        match entry {
            None => path.missing = Some(Missing::of(MissingKind::FrontDoor)),
            Some(_) if !self.ov.edges => path.missing = Some(Missing::of(MissingKind::Edges)),
            Some(e) => {
                let mut deps: Vec<Ix> = self
                    .g
                    .out
                    .row(e.file)
                    .filter(|&i| {
                        self.filter
                            .accepts(self.g.out.kind[i], self.g.out.confidence[i])
                    })
                    .map(|i| self.g.out.target[i])
                    .filter(|&t| t != e.file && self.g.is_live(t))
                    .collect();
                deps.sort_unstable_by(|a, b| self.g.path(*a).cmp(self.g.path(*b)));
                deps.dedup();
                let scope = Some(self.nref(e.file));
                if deps.is_empty() {
                    path.sentences.push(say(
                        Template::StopPathNone,
                        vec![self.node_value("path", e.file)],
                    ));
                } else {
                    let d: BTreeSet<Ix> = deps.iter().map(|&t| self.ov.area[t as usize]).collect();
                    path.sentences.push(say(
                        Template::StopPath,
                        vec![
                            self.node_value("path", e.file),
                            Value::new(
                                "count",
                                deps.len().to_string(),
                                count(CountOf::DirectDependencies, scope.clone()),
                            ),
                            Value::new(
                                "parts",
                                d.len().to_string(),
                                count(CountOf::DependencyAreas, scope),
                            ),
                        ],
                    ));
                }
                path.focus = deps
                    .iter()
                    .take(STOP_NODES)
                    .map(|&t| self.nref(t))
                    .collect();
                path.camera = std::iter::once(self.nref(e.file))
                    .chain(path.focus.iter().cloned())
                    .collect();
                path.handoff.push(Handoff::ReadingOrder {
                    from: self.nref(e.file),
                });
            }
        }

        // 4. The heart: the top landmark.
        let mut heart = stop(StopKind::Heart);
        if !self.ov.edges {
            heart.missing = Some(Missing::of(MissingKind::Edges));
        } else if let Some(&top) = self.ov.landmarks.first() {
            heart.camera = vec![self.nref(top)];
            heart.focus = heart.camera.clone();
            heart.sentences.push(self.landmark_sentence(top));
            heart.handoff.push(Handoff::BlastRadius {
                node: self.nref(top),
            });
        }

        // 5. The outside world: packages by the units declaring them, until
        // docks exist.
        let mut outside = stop(StopKind::OutsideWorld);
        match packages.ranked.first() {
            Some((name, by)) => {
                outside.focus = by.iter().take(STOP_NODES).map(|&m| self.nref(m)).collect();
                outside.camera = outside.focus.clone();
                outside
                    .sentences
                    .push(self.package_sentence(packages, name, by));
                outside.handoff.push(Handoff::Search {
                    query: Some(name.clone()),
                });
            }
            None => outside.missing = Some(Missing::of(MissingKind::Packages)),
        }

        // 6. Where next.
        let mut next = stop(StopKind::WhereNext);
        next.sentences
            .push(say(Template::StopWhereNext, Vec::new()));
        next.handoff.push(Handoff::Search { query: None });
        if let Some(e) = entry {
            next.handoff.push(Handoff::ReadingOrder {
                from: self.nref(e.file),
            });
        }
        if matches!(self.history, HistoryInput::Rows(r) if !r.is_empty()) {
            next.handoff.push(Handoff::Timeline);
        }
        next.handoff.push(Handoff::LearningMode);

        // Only stops with something to show (#579): a stop is carried when
        // it has a camera target, and "where next" only after another
        // stop. A stop left out for want of data is named by its row's
        // `missing` and the briefing's own; an empty folder has no tour.
        let mut tour: Vec<Stop> = [city, door, path, heart, outside]
            .into_iter()
            .filter(|s| !s.camera.is_empty())
            .collect();
        if !tour.is_empty() {
            tour.push(next);
        }
        tour
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_dates() {
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(1_700_000_000), "2023-11-14");
        assert_eq!(utc_date(951_782_400), "2000-02-29");
        assert_eq!(utc_date(-86_400), "1969-12-31");
    }

    #[test]
    fn percentages_round_half_up() {
        assert_eq!(pct(1, 3), 33);
        assert_eq!(pct(2, 3), 67);
        assert_eq!(pct(1, 2), 50);
        assert_eq!(pct(0, 0), 0);
    }
}
