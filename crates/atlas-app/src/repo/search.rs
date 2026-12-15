//! The search service of the open repository (story #424, SDD 10).
//!
//! Three searches, each with its own lane (a newer request of a kind stops
//! the older one of that kind):
//!
//! - **Names**, on every keystroke: the in-memory [`NameIndex`] of every
//!   file and symbol, ranked by reach, searched in ranges split over the
//!   search pool and merged ([`search_range`], [`TopHits::merge`]).
//! - **Text** and **topics**, after a pause of
//!   [`atlas_api::search::SEARCH_PAUSE_MS`]: `atlas_index::text::search`
//!   and `atlas_index::topic::search` on a read-only connection to the
//!   index file, opened for the query and closed after it, so the service
//!   never holds the file while a rebuild replaces it.
//!
//! The repository thread feeds it ([`SearchService::open`],
//! [`SearchService::changed`], [`SearchService::measured`],
//! [`SearchService::close`]); the work happens on the `atlas-search` thread,
//! never on the repository thread. The name index is built when an index is
//! ready, patched on every change ([`NameIndex::apply`]) and re-ranked from
//! reach after each measure.
//!
//! The Tauri commands reach the service through [`shared`], one per
//! process (one repository per window, one window), unless a test put its
//! own in Tauri's state.
//!
//! Repository files are read only at their stored path under the root,
//! never through a link, and at most [`MAX_READ_BYTES`].

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use atlas_api::search::{
    self as api, HitLine, MAX_ANSWER_BYTES, MAX_COUNTED, MAX_LINE_CHARS, MAX_NAME_HITS,
    MAX_REASONS, MAX_TEXT_HITS, MAX_TEXT_LINES, MAX_TOPIC_HITS, MatchTier, NameAnswer, NameField,
    SearchBackend, StrengthCounts, TextAnswer, TextColumn, TopicAnswer, TopicHit, TopicReason,
    clip_line, text_cost,
};
use atlas_api::{ApiError, ErrorCode, NodeId, NodeKind};
use atlas_core::MetricKey;
use atlas_graph::Store;
use atlas_graph::search::{
    Field, NameIndex, NameRow, Query, SearchOpts, Tier, TopHits, finish, search_range,
};
use atlas_graph::text::{Columns, TextQuery};
use atlas_graph::topic::{Strength, TopicOptions};
use atlas_index::GraphChange;
use atlas_index::topic::Loaded;
use rayon::prelude::*;

/// Name index entries below which a query runs on the calling thread:
/// splitting costs more than it saves.
pub const SPLIT_MIN_ENTRIES: usize = 65_536;

/// The note when the index has no full-text table.
pub const NO_TEXT_INDEX: &str =
    "no text index: words in code, comments and strings are not searched";

/// Longest query taken, in bytes; a longer one is refused (a name query
/// over 256 bytes already matches nothing).
pub const MAX_QUERY_BYTES: usize = 1024;

/// Characters kept of a note.
const MAX_NOTE_CHARS: usize = 200;

/// Bytes of a file read at most to show its lines.
pub const MAX_READ_BYTES: u64 = 8 << 20;

/// A kind of search; each has its own cancel lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Names = 0,
    Text = 1,
    Topic = 2,
}

/// What the service knows of the open repository.
enum Slot {
    /// No repository open.
    None,
    /// A repository is open; its index is not ready (or not read yet).
    Pending,
    Ready(Arc<SearchRepo>),
}

/// The searchable state of one ready index.
pub struct SearchRepo {
    root: PathBuf,
    store_path: PathBuf,
    names: RwLock<NameIndex>,
    table: Loaded,
}

impl SearchRepo {
    /// Live entries of the name index.
    #[must_use]
    pub fn names_live(&self) -> usize {
        read(&self.names).live()
    }

    fn store(&self) -> Result<Store, ApiError> {
        Store::open_read_only(&self.store_path)
            .map_err(|e| ApiError::new(ErrorCode::Internal, format!("cannot read the index: {e}")))
    }
}

enum Feed {
    Open {
        generation: u64,
        root: PathBuf,
        store_path: PathBuf,
    },
    Changed {
        generation: u64,
        removed: Vec<atlas_core::NodeId>,
        files: Vec<atlas_core::NodeId>,
    },
    Measured {
        generation: u64,
    },
}

/// The search service. Every method may block but for the feed methods,
/// which only queue work.
pub struct SearchService {
    slot: RwLock<Slot>,
    /// Bumped by every open and close; feed work for an older one is
    /// dropped.
    generation: AtomicU64,
    /// The repository thread feeding it now ([`SearchService::attach`]).
    owner: AtomicU64,
    lanes: [AtomicU64; 3],
    pause: Duration,
    pool: OnceLock<Option<rayon::ThreadPool>>,
    feed: Mutex<Option<Sender<Job>>>,
}

/// Work for the `atlas-search` thread.
type Job = Box<dyn FnOnce() + Send>;

fn read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The service the commands use: the one in Tauri's state when a test put
/// one there, else the process's.
#[must_use]
pub fn shared() -> Arc<SearchService> {
    static SHARED: OnceLock<Arc<SearchService>> = OnceLock::new();
    SHARED
        .get_or_init(|| {
            Arc::new(SearchService::new(Duration::from_millis(u64::from(
                api::SEARCH_PAUSE_MS,
            ))))
        })
        .clone()
}

impl SearchService {
    /// A service with no repository, pausing `pause` before text and topic
    /// queries.
    #[must_use]
    pub fn new(pause: Duration) -> SearchService {
        SearchService {
            slot: RwLock::new(Slot::None),
            generation: AtomicU64::new(0),
            owner: AtomicU64::new(0),
            lanes: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            pause,
            pool: OnceLock::new(),
            feed: Mutex::new(None),
        }
    }

    // ---- The feed, from the repository thread. Never blocks on a search.

    /// A repository thread starts: from now on only the returned feed
    /// changes the service; a feed of an earlier thread (one that did not
    /// stop in time) is ignored, so it cannot close or patch the new one.
    pub fn attach(self: &Arc<Self>) -> SearchFeed {
        let owner = self.owner.fetch_add(1, Ordering::SeqCst) + 1;
        self.opening();
        SearchFeed {
            service: self.clone(),
            owner,
        }
    }

    /// A repository is open and its index is not ready yet: searches
    /// answer `notFound` until [`SearchService::open`]. Keeps nothing of
    /// another repository.
    pub fn opening(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        *write(&self.slot) = Slot::Pending;
    }

    /// The index of `root` in `store_path` is ready (a first open, or a
    /// rebuild replaced it): build the name index on the search thread.
    /// The last ready state keeps answering until the new one is built.
    pub fn open(self: &Arc<Self>, root: PathBuf, store_path: PathBuf) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if matches!(*read(&self.slot), Slot::None) {
            *write(&self.slot) = Slot::Pending;
        }
        self.send(Feed::Open {
            generation,
            root,
            store_path,
        });
    }

    /// A change reached the index: patch the name index.
    pub fn changed(self: &Arc<Self>, change: &GraphChange) {
        let mut files: Vec<atlas_core::NodeId> = change
            .added
            .iter()
            .chain(&change.updated)
            .chain(&change.symbols_changed)
            .copied()
            .collect();
        files.sort_unstable();
        files.dedup();
        if files.is_empty() && change.removed.is_empty() {
            return;
        }
        self.send(Feed::Changed {
            generation: self.generation.load(Ordering::SeqCst),
            removed: change.removed.clone(),
            files,
        });
    }

    /// The measure stage wrote new reach values: rank files by them.
    pub fn measured(self: &Arc<Self>) {
        self.send(Feed::Measured {
            generation: self.generation.load(Ordering::SeqCst),
        });
    }

    /// The repository closed.
    pub fn close(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        *write(&self.slot) = Slot::None;
    }

    /// Blocks until the feed queued so far is done. For tests and
    /// measurements.
    pub fn settle(self: &Arc<Self>) {
        let (tx, rx) = mpsc::channel();
        self.send_fn(Box::new(move || {
            let _ = tx.send(());
        }));
        let _ = rx.recv();
    }

    /// The ready state, if any.
    #[must_use]
    pub fn ready(&self) -> Option<Arc<SearchRepo>> {
        match &*read(&self.slot) {
            Slot::Ready(r) => Some(r.clone()),
            _ => None,
        }
    }

    fn send(self: &Arc<Self>, msg: Feed) {
        let me = Arc::downgrade(self);
        self.send_fn(Box::new(move || {
            if let Some(s) = me.upgrade() {
                s.feed_one(msg);
            }
        }));
    }

    fn send_fn(&self, job: Job) {
        let mut feed = self
            .feed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let job = match feed.as_ref() {
            None => job,
            Some(tx) => match tx.send(job) {
                Ok(()) => return,
                Err(mpsc::SendError(job)) => job,
            },
        };
        let (tx, rx) = mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new()
            .name("atlas-search".into())
            .spawn(move || feed_thread(&rx));
        match spawned {
            Ok(_) => {
                let _ = tx.send(job);
                *feed = Some(tx);
            }
            Err(e) => eprintln!("atlas-app: could not start the search thread: {e}"),
        }
    }

    fn feed_one(&self, msg: Feed) {
        let current = |g: u64| self.generation.load(Ordering::SeqCst) == g;
        match msg {
            Feed::Open {
                generation,
                root,
                store_path,
            } => {
                if !current(generation) {
                    return;
                }
                match build(&root, &store_path) {
                    Ok(repo) => {
                        // A close or a newer open since: drop it.
                        let mut slot = write(&self.slot);
                        if current(generation) {
                            *slot = Slot::Ready(Arc::new(repo));
                        }
                    }
                    Err(e) => eprintln!("atlas-app: search is not available: {e}"),
                }
            }
            Feed::Changed {
                generation,
                removed,
                files,
            } => {
                let Some(repo) = self.ready().filter(|_| current(generation)) else {
                    return;
                };
                if let Err(e) = patch(&repo, &removed, &files) {
                    eprintln!("atlas-app: the name index was not patched: {e}");
                }
            }
            Feed::Measured { generation } => {
                let Some(repo) = self.ready().filter(|_| current(generation)) else {
                    return;
                };
                if let Err(e) = rank(&repo) {
                    eprintln!("atlas-app: names were not ranked by reach: {e}");
                }
            }
        }
    }

    // ---- Lanes.

    /// Starts a request in `lane`: every older one there is stale from now.
    pub fn begin(&self, lane: Lane) -> u64 {
        self.lanes[lane as usize].fetch_add(1, Ordering::SeqCst) + 1
    }

    /// `ticket` is still the newest request of `lane`.
    #[must_use]
    pub fn is_current(&self, lane: Lane, ticket: u64) -> bool {
        self.lanes[lane as usize].load(Ordering::SeqCst) == ticket
    }

    fn repo(&self) -> Result<Arc<SearchRepo>, ApiError> {
        match &*read(&self.slot) {
            Slot::None => Err(ApiError::new(
                ErrorCode::NoRepository,
                "no repository is open",
            )),
            Slot::Pending => Err(ApiError::new(ErrorCode::NotFound, "the index is not ready")),
            Slot::Ready(r) => Ok(r.clone()),
        }
    }

    fn pool(&self) -> Option<&rayon::ThreadPool> {
        self.pool
            .get_or_init(|| {
                let n = std::thread::available_parallelism().map_or(1, usize::from);
                rayon::ThreadPoolBuilder::new()
                    .num_threads(n)
                    .thread_name(|i| format!("atlas-search-{i}"))
                    .build()
                    .ok()
            })
            .as_ref()
    }

    // ---- The searches.

    /// Name search under `ticket` of the names lane.
    pub fn names_with(
        &self,
        ticket: u64,
        query: String,
        limit: u32,
    ) -> Result<NameAnswer, ApiError> {
        check_query(&query)?;
        let repo = self.repo()?;
        let start = Instant::now();
        let limit = limit.clamp(1, MAX_NAME_HITS) as usize;
        let ix = read(&repo.names);
        let q = Query::new(&query, SearchOpts::default());
        let stale = || !self.is_current(Lane::Names, ticket);
        // One more than counted, to know the count stopped.
        let counted = MAX_COUNTED as usize;
        let Some(top) = self.top_hits(&ix, &q, counted.max(limit) + 1, &stale) else {
            return Ok(NameAnswer {
                query,
                hits: Vec::new(),
                cancelled: true,
                truncated: false,
                total: 0,
                total_capped: false,
                ms: ms(start),
            });
        };
        let found = finish(&ix, &q, top);
        let (total, total_capped) = count(found.len());
        let mut truncated = found.len() > limit;
        let mut budget = Budget::after(&query, &[]);
        let mut hits = Vec::with_capacity(found.len().min(limit));
        for h in found.into_iter().take(limit) {
            let e = h.entry as usize;
            let raw = match h.field {
                Field::Name => ix.short_name(e),
                Field::Path | Field::Qualified => ix.full_text(e),
            };
            let (text, matched) = utf16_positions(raw, &h.matched);
            let path = ix.path(e).map(|p| String::from_utf8_lossy(p).into_owned());
            if !budget.take(
                text_cost(&text) + path.as_deref().map_or(4, text_cost) + 4 * matched.len() + 120,
            ) {
                truncated = true;
                break;
            }
            hits.push(api::NameHit {
                id: NodeId::from(h.node),
                kind: NodeKind::from(h.kind),
                text,
                field: match h.field {
                    Field::Name => NameField::Name,
                    Field::Path => NameField::Path,
                    Field::Qualified => NameField::Qualified,
                },
                tier: match h.tier {
                    Tier::Exact => MatchTier::Exact,
                    Tier::Prefix => MatchTier::Prefix,
                    Tier::WordStart => MatchTier::WordStart,
                    Tier::Other => MatchTier::Other,
                },
                matched,
                path,
                rank: h.rank,
            });
        }
        drop(ix);
        Ok(NameAnswer {
            query,
            hits,
            cancelled: false,
            truncated,
            total,
            total_capped,
            ms: ms(start),
        })
    }

    /// The best `limit` candidates, split over the pool for a large index;
    /// `None` when `stale` said so between ranges.
    fn top_hits(
        &self,
        ix: &NameIndex,
        q: &Query,
        limit: usize,
        stale: &(dyn Fn() -> bool + Sync),
    ) -> Option<TopHits> {
        let n = ix.len();
        let pool = (n >= SPLIT_MIN_ENTRIES).then(|| self.pool()).flatten();
        let Some(pool) = pool else {
            let mut top = TopHits::new(limit);
            search_range(ix, q, 0..n, &mut top);
            return (!stale()).then_some(top);
        };
        let ranges = split(n, pool.current_num_threads() * 4);
        let parts: Vec<Option<TopHits>> = pool.install(|| {
            ranges
                .into_par_iter()
                .map(|r| {
                    if stale() {
                        return None;
                    }
                    let mut top = TopHits::new(limit);
                    search_range(ix, q, r, &mut top);
                    Some(top)
                })
                .collect()
        });
        let mut all = TopHits::new(limit);
        for p in parts {
            all.merge(ix, p?);
        }
        (!stale()).then_some(all)
    }

    /// `repo` is still the ready state: no close or newer index since.
    fn still(&self, repo: &Arc<SearchRepo>) -> bool {
        self.ready().is_some_and(|r| Arc::ptr_eq(&r, repo))
    }

    /// Waits the pause; `false` when a newer request came meanwhile.
    fn pause_for(&self, lane: Lane, ticket: u64) -> bool {
        let end = Instant::now() + self.pause;
        loop {
            if !self.is_current(lane, ticket) {
                return false;
            }
            let now = Instant::now();
            if now >= end {
                return true;
            }
            std::thread::sleep((end - now).min(Duration::from_millis(10)));
        }
    }

    /// Text search under `ticket` of the text lane, after the pause.
    pub fn text_with(
        &self,
        ticket: u64,
        query: String,
        limit: u32,
    ) -> Result<TextAnswer, ApiError> {
        check_query(&query)?;
        self.repo()?;
        let cancelled = |query: String| TextAnswer {
            query,
            hits: Vec::new(),
            cancelled: true,
            truncated: false,
            total: 0,
            total_capped: false,
            notes: Vec::new(),
            ms: 0.0,
        };
        if !self.pause_for(Lane::Text, ticket) {
            return Ok(cancelled(query));
        }
        // The repository as it is after the pause: a close or another open
        // meanwhile is not answered from the old one.
        let repo = self.repo()?;
        let start = Instant::now();
        let limit = limit.clamp(1, MAX_TEXT_HITS);
        let store = repo.store()?;
        let mut notes = Vec::new();
        if !has_text_index(&store)? {
            notes.push(NO_TEXT_INDEX.to_owned());
        }
        let mut q = TextQuery::new(query.clone(), limit + 1);
        q.prefix_last = true;
        let found = atlas_index::text::search(&store, &repo.root, &q).map_err(internal)?;
        if !self.is_current(Lane::Text, ticket) || !self.still(&repo) {
            return Ok(cancelled(query));
        }
        // Without a phrase the store's rows are the matches: count them
        // there, without reading files. A phrase is checked against files,
        // so only the confirmed ones count.
        // A phrase needs a pair of quotes (`atlas_index::text` reads an odd
        // last quote as opening nothing). Counting as a phrase when in doubt
        // only makes the count a lower bound, which `totalCapped` says.
        let (total, total_capped) = if query.matches('"').count() >= 2 {
            let (n, capped) = count(found.len());
            (n, capped || found.len() > limit as usize)
        } else {
            let mut all = q.clone();
            all.limit = MAX_COUNTED + 1;
            count(store.search_text(&all).map_err(internal)?.len())
        };
        let mut truncated = found.len() > limit as usize;
        let mut files = FileCache::new(&repo.root);
        let mut budget = Budget::after(&query, &notes);
        let mut hits = Vec::new();
        for h in found.into_iter().take(limit as usize) {
            let Some(node) = store.node(h.node).map_err(internal)? else {
                continue;
            };
            let file = node.file.unwrap_or(node.id);
            let path = files.path_of(&store, file)?;
            let lines: Vec<HitLine> = h
                .lines
                .iter()
                .take(MAX_TEXT_LINES)
                .filter_map(|&l| files.line(path.as_bytes(), l))
                .collect();
            // Lines that cannot be read now are not shown and not counted.
            let unread =
                u32::try_from(h.lines.len().min(MAX_TEXT_LINES) - lines.len()).unwrap_or(0);
            let hit = api::TextHit {
                id: NodeId::from(node.id),
                kind: NodeKind::from(node.kind),
                name: clip_line(&node.name),
                path: String::from_utf8_lossy(path.as_bytes()).into_owned(),
                file: NodeId::from(file),
                columns: [
                    (Columns::IDENT, TextColumn::Ident),
                    (Columns::COMMENT, TextColumn::Comment),
                    (Columns::STRING, TextColumn::String),
                ]
                .into_iter()
                .filter(|(c, _)| h.columns.contains(*c))
                .map(|(_, t)| t)
                .collect(),
                lines,
                matching_lines: h.matching_lines.saturating_sub(unread),
            };
            let cost = text_cost(&hit.name)
                + text_cost(&hit.path)
                + hit
                    .lines
                    .iter()
                    .map(|l| text_cost(&l.text) + 24)
                    .sum::<usize>()
                + 140;
            if !budget.take(cost) {
                truncated = true;
                break;
            }
            hits.push(hit);
        }
        Ok(TextAnswer {
            query,
            hits,
            cancelled: false,
            truncated,
            total,
            total_capped,
            notes,
            ms: ms(start),
        })
    }

    /// Topic search under `ticket` of the topic lane, after the pause.
    pub fn topic_with(
        &self,
        ticket: u64,
        query: String,
        limit: u32,
    ) -> Result<TopicAnswer, ApiError> {
        check_query(&query)?;
        self.repo()?;
        let cancelled = |query: String| TopicAnswer {
            query,
            topic: None,
            hits: Vec::new(),
            counts: StrengthCounts::default(),
            cancelled: true,
            truncated: false,
            total: 0,
            total_capped: false,
            notes: Vec::new(),
            ms: 0.0,
        };
        if !self.pause_for(Lane::Topic, ticket) {
            return Ok(cancelled(query));
        }
        let repo = self.repo()?;
        let start = Instant::now();
        let limit = limit.clamp(1, MAX_TOPIC_HITS);
        let store = repo.store()?;
        let opts = TopicOptions {
            limit: limit as usize,
            ..TopicOptions::default()
        };
        let result = {
            let names = read(&repo.names);
            atlas_index::topic::search(&store, &repo.root, &names, &repo.table.table, &query, opts)
                .map_err(internal)?
        };
        if !self.is_current(Lane::Topic, ticket) || !self.still(&repo) {
            return Ok(cancelled(query));
        }
        let mut notes = Vec::new();
        if let Some(e) = &repo.table.error {
            notes.push(note(format!(
                "{} was not used: {e}",
                atlas_index::topic::PROJECT_FILE
            )));
        }
        let Some(result) = result else {
            return Ok(TopicAnswer {
                query,
                topic: None,
                hits: Vec::new(),
                counts: StrengthCounts::default(),
                cancelled: false,
                truncated: false,
                total: 0,
                total_capped: false,
                notes,
                ms: ms(start),
            });
        };
        for s in &result.sources {
            if !s.available && s.source == atlas_graph::topic::Source::Text {
                notes.push(NO_TEXT_INDEX.to_owned());
            } else if !s.available {
                notes.push(note(format!("{}: {}", s.source.name(), s.note)));
            } else if s.truncated {
                notes.push(format!(
                    "{}: stopped at a cap, more may match",
                    s.source.name()
                ));
            }
        }
        let sat = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
        let counts = StrengthCounts {
            strong: sat(result.counts[0]),
            likely: sat(result.counts[1]),
            mentioned: sat(result.counts[2]),
        };
        let total: u64 = result.counts.iter().sum();
        // A source that stopped at its cap may have left matches uncounted.
        let total_capped = result.sources.iter().any(|s| s.truncated);
        let mut truncated = total > result.matches.len() as u64;
        let mut files = FileCache::new(&repo.root);
        let mut budget = Budget::after(&query, &notes);
        let mut hits = Vec::new();
        for m in result.matches {
            let path = m.path.as_bytes().to_vec();
            let kept = m.reasons.len().min(MAX_REASONS);
            let more = m.more_reasons + (m.reasons.len() - kept) as u32;
            let reasons: Vec<TopicReason> = m
                .reasons
                .into_iter()
                .take(kept)
                .map(|r| TopicReason {
                    text: clip_line(&r.evidence.describe()),
                    strength: strength(r.evidence.strength()),
                    node: NodeId::from(r.node),
                    line: r.line.and_then(|l| files.line(&path, l)),
                    count: r.count,
                })
                .collect();
            let hit = TopicHit {
                file: NodeId::from(m.file),
                path: m.path,
                strength: strength(m.strength),
                reasons,
                more_reasons: more,
            };
            let cost = text_cost(&hit.path)
                + hit
                    .reasons
                    .iter()
                    .map(|r| {
                        text_cost(&r.text)
                            + r.line.as_ref().map_or(4, |l| text_cost(&l.text) + 24)
                            + 90
                    })
                    .sum::<usize>()
                + 100;
            if !budget.take(cost) {
                truncated = true;
                break;
            }
            hits.push(hit);
        }
        Ok(TopicAnswer {
            query,
            topic: (!result.fallback).then_some(result.topic.title),
            hits,
            counts,
            cancelled: false,
            truncated,
            total: u32::try_from(total).unwrap_or(u32::MAX),
            total_capped,
            notes,
            ms: ms(start),
        })
    }
}

impl SearchBackend for SearchService {
    fn search_names(&self, query: String, limit: u32) -> Result<NameAnswer, ApiError> {
        let ticket = self.begin(Lane::Names);
        self.names_with(ticket, query, limit)
    }

    fn search_text(&self, query: String, limit: u32) -> Result<TextAnswer, ApiError> {
        let ticket = self.begin(Lane::Text);
        self.text_with(ticket, query, limit)
    }

    fn search_topic(&self, query: String, limit: u32) -> Result<TopicAnswer, ApiError> {
        let ticket = self.begin(Lane::Topic);
        self.topic_with(ticket, query, limit)
    }
}

/// What one repository thread feeds the service through.
pub struct SearchFeed {
    service: Arc<SearchService>,
    owner: u64,
}

impl SearchFeed {
    fn mine(&self) -> bool {
        self.service.owner.load(Ordering::SeqCst) == self.owner
    }

    /// The index in `store_path` is ready ([`SearchService::open`]).
    pub fn open(&self, root: PathBuf, store_path: PathBuf) {
        if self.mine() {
            self.service.open(root, store_path);
        }
    }

    /// A change reached the index ([`SearchService::changed`]).
    pub fn changed(&self, change: &GraphChange) {
        if self.mine() {
            self.service.changed(change);
        }
    }

    /// New reach values were stored ([`SearchService::measured`]).
    pub fn measured(&self) {
        if self.mine() {
            self.service.measured();
        }
    }

    /// The repository thread ends ([`SearchService::close`]). Also done
    /// when the feed is dropped, so a thread that panics leaves no stale
    /// index answering.
    pub fn close(&self) {
        if self.mine() {
            self.service.close();
        }
    }
}

impl Drop for SearchFeed {
    fn drop(&mut self) {
        self.close();
    }
}

fn feed_thread(rx: &Receiver<Job>) {
    while let Ok(job) = rx.recv() {
        job();
    }
}

fn check_query(query: &str) -> Result<(), ApiError> {
    if query.len() > MAX_QUERY_BYTES {
        return Err(ApiError::new(
            ErrorCode::Refused,
            format!("a search is at most {MAX_QUERY_BYTES} bytes"),
        ));
    }
    Ok(())
}

fn note(text: String) -> String {
    match text.char_indices().nth(MAX_NOTE_CHARS) {
        None => text,
        Some((cut, _)) => format!("{}…", &text[..cut]),
    }
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

fn ms(t: Instant) -> f32 {
    (t.elapsed().as_secs_f64() * 1e3) as f32
}

fn strength(s: Strength) -> api::Strength {
    match s {
        Strength::Strong => api::Strength::Strong,
        Strength::Likely => api::Strength::Likely,
        Strength::Mentioned => api::Strength::Mentioned,
    }
}

/// The count to report for `n` matches found when at most
/// [`MAX_COUNTED`] + 1 were looked for.
fn count(n: usize) -> (u32, bool) {
    let capped = n > MAX_COUNTED as usize;
    (
        u32::try_from(n).unwrap_or(u32::MAX).min(MAX_COUNTED),
        capped,
    )
}

/// `n` entries in about `parts` ranges.
fn split(n: usize, parts: usize) -> Vec<Range<usize>> {
    let size = n.div_ceil(parts.max(1)).max(1);
    (0..n).step_by(size).map(|s| s..(s + size).min(n)).collect()
}

/// The answer's byte budget.
#[derive(Default)]
struct Budget(usize);

impl Budget {
    /// The budget of an answer that echoes `query` and carries `notes`.
    fn after(query: &str, notes: &[String]) -> Budget {
        Budget(text_cost(query) + notes.iter().map(|n| text_cost(n)).sum::<usize>() + 200)
    }

    /// Takes `cost` bytes; `false` (and nothing taken) past the budget.
    fn take(&mut self, cost: usize) -> bool {
        if self.0 + cost > MAX_ANSWER_BYTES {
            return false;
        }
        self.0 += cost;
        true
    }
}

/// `raw` as a string (lossy), and the byte offsets `matched` as UTF-16
/// offsets in it, one per matched character.
#[must_use]
pub fn utf16_positions(raw: &[u8], matched: &[u32]) -> (String, Vec<u32>) {
    let mut text = String::with_capacity(raw.len());
    // For each byte of `raw`, the UTF-16 offset of the character it is in.
    let mut at = vec![0u32; raw.len()];
    let mut units = 0u32;
    let mut byte = 0usize;
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            for b in 0..c.len_utf8() {
                at[byte + b] = units;
            }
            byte += c.len_utf8();
            units += c.len_utf16() as u32;
            text.push(c);
        }
        let bad = chunk.invalid().len();
        if bad > 0 {
            at[byte..byte + bad].fill(units);
            byte += bad;
            units += 1;
            text.push(char::REPLACEMENT_CHARACTER);
        }
    }
    let mut out: Vec<u32> = matched
        .iter()
        .filter_map(|&b| at.get(b as usize).copied())
        .collect();
    out.dedup();
    (text, out)
}

/// The name index of the store at `store_path`, ranked by stored reach,
/// and the topic table of `root`.
fn build(root: &Path, store_path: &Path) -> atlas_core::Result<SearchRepo> {
    let store = Store::open_read_only(store_path)?;
    let mut names = NameIndex::from_store(&store)?;
    let reach = reach_of(&store)?;
    if !reach.is_empty() {
        names.set_file_ranks(|id| reach.get(&id).copied().unwrap_or(0.0));
    }
    drop(store);
    Ok(SearchRepo {
        root: root.to_path_buf(),
        store_path: store_path.to_path_buf(),
        names: RwLock::new(names),
        table: atlas_index::topic::load_table(root),
    })
}

fn has_text_index(store: &Store) -> Result<bool, ApiError> {
    Ok(store
        .meta(atlas_graph::schema::meta_key::TEXT_INDEX)
        .map_err(internal)?
        .as_deref()
        == Some("1"))
}

fn reach_of(store: &Store) -> atlas_core::Result<HashMap<atlas_core::NodeId, f32>> {
    Ok(store
        .metrics(MetricKey::Reach)?
        .into_iter()
        .map(|(id, v)| (id, v as f32))
        .collect())
}

/// Removes `removed` and re-reads `files` with their symbols. Rows are
/// read before the index is locked, and the scans run under the read lock
/// ([`NameIndex::plan_apply`]): searches wait only for the dead bits and the
/// new rows ([`NameIndex::apply_plan`]), and for the swap of a compacted
/// copy made under the read lock.
fn patch(
    repo: &SearchRepo,
    removed: &[atlas_core::NodeId],
    files: &[atlas_core::NodeId],
) -> atlas_core::Result<()> {
    let store = Store::open_read_only(&repo.store_path)?;
    let mut rows = Vec::new();
    let mut gone: Vec<atlas_core::NodeId> = removed.to_vec();
    for &f in files {
        match store.node(f)? {
            Some(n) if n.kind == atlas_core::NodeKind::File => {
                rows.extend(NameRow::from_node(&n));
                rows.extend(store.symbols_of(f)?.iter().filter_map(NameRow::from_node));
            }
            // A container (not indexed), or a row gone since.
            Some(_) => {}
            None => gone.push(f),
        }
    }
    if !files.is_empty() {
        // New rows come with rank 0: give the files their stored reach
        // (their symbols take it from them). The rest keep theirs.
        let want: HashSet<atlas_core::NodeId> = files.iter().copied().collect();
        let reach: HashMap<atlas_core::NodeId, f32> = reach_of(&store)?
            .into_iter()
            .filter(|(id, _)| want.contains(id))
            .collect();
        for r in &mut rows {
            if r.kind() == atlas_graph::search::NameKind::File
                && let Some(&v) = reach.get(&r.id())
            {
                *r = r.clone().with_rank(v);
            }
        }
    }
    drop(store);
    apply_rows(&repo.names, &gone, rows);
    Ok(())
}

/// [`NameIndex::apply`] with the scans and the compaction under the read
/// lock. Only the search thread changes the index; a change between the
/// two locks is caught by the index's generation and planned again.
fn apply_rows(names: &RwLock<NameIndex>, gone: &[atlas_core::NodeId], rows: Vec<NameRow>) {
    let plan = read(names).plan_apply(gone, rows);
    write(names).apply_plan(plan);
    let compacted = {
        let ix = read(names);
        ix.needs_compact().then(|| ix.compacted())
    };
    if let Some(c) = compacted {
        let mut ix = write(names);
        if c.generation() == ix.generation() + 1 {
            *ix = c;
        } else if ix.needs_compact() {
            ix.compact();
        }
    }
}

/// Ranks every file by its stored reach. The new ranks are worked out
/// under the read lock and swapped in under the write lock.
fn rank(repo: &SearchRepo) -> atlas_core::Result<()> {
    let store = Store::open_read_only(&repo.store_path)?;
    let reach = reach_of(&store)?;
    drop(store);
    let by_reach = |id: atlas_core::NodeId| reach.get(&id).copied().unwrap_or(0.0);
    let plan = read(&repo.names).plan_file_ranks(by_reach);
    let mut ix = write(&repo.names);
    if let Err(_stale) = ix.apply_file_ranks(plan) {
        ix.set_file_ranks(by_reach);
    }
    Ok(())
}

/// Files read for one answer, by path, as their lines.
struct FileCache<'a> {
    root: &'a Path,
    paths: HashMap<atlas_core::NodeId, atlas_core::RepoPath>,
    lines: HashMap<Vec<u8>, Option<Vec<String>>>,
}

impl<'a> FileCache<'a> {
    fn new(root: &'a Path) -> Self {
        FileCache {
            root,
            paths: HashMap::new(),
            lines: HashMap::new(),
        }
    }

    fn path_of(
        &mut self,
        store: &Store,
        file: atlas_core::NodeId,
    ) -> Result<atlas_core::RepoPath, ApiError> {
        if let Some(p) = self.paths.get(&file) {
            return Ok(p.clone());
        }
        let p = store
            .node(file)
            .map_err(internal)?
            .map(|n| n.path)
            .unwrap_or_default();
        self.paths.insert(file, p.clone());
        Ok(p)
    }

    /// Line `line` (1-based) of the file at `path`, clipped.
    fn line(&mut self, path: &[u8], line: u32) -> Option<HitLine> {
        let root = self.root;
        let lines = self
            .lines
            .entry(path.to_vec())
            .or_insert_with(|| read_lines(root, &super::nodes::join(root, path)));
        let text = lines.as_ref()?.get(line.checked_sub(1)? as usize)?;
        Some(HitLine {
            line,
            text: clip_line(text),
        })
    }
}

/// The lines of a regular file under `root` (the canonical root), never
/// through a link, at most [`MAX_READ_BYTES`]; `None` otherwise. A folder
/// on the way that became a link to somewhere outside the root is refused
/// too. Only enough of each line is kept to show it.
fn read_lines(root: &Path, path: &Path) -> Option<Vec<String>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_READ_BYTES {
        return None;
    }
    let real = path.canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    if !real.starts_with(&root) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(
        text.split('\n')
            .map(|l| {
                let l = l.strip_suffix('\r').unwrap_or(l);
                // Keep a few characters past the clip so it can mark the cut.
                match l.char_indices().nth(MAX_LINE_CHARS * 2) {
                    Some((cut, _)) => l[..cut].to_owned(),
                    None => l.to_owned(),
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
