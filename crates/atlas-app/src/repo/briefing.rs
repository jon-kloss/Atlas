//! The briefing and the first tour of the open repository (story #367;
//! SDD 11.1, 11.2; decisions 0039 and 0040), and what the user has already
//! seen of its first open.
//!
//! The briefing is computed by `atlas_index::briefing` (story #366) from the
//! graph the app already holds, the history stored in the index, and the
//! README and manifests read from the repository folder. It is converted
//! here into the interface's shape (`atlas_api::briefing`): words and the
//! places they name. The "who to ask" row is dropped: it would need author
//! names, which M2 does not put on screen. Nothing here reads author names.
//!
//! What the user has seen of the first open ([`FirstOpen`]) is a small JSON
//! file in the repository's cache folder ([`FIRST_OPEN_FILE`]), never in the
//! repository, so the first-view rule and the tour offer are shown once
//! (decision 0039).

use std::path::{Path, PathBuf};

use atlas_api::briefing::{
    Briefing, BriefingDoc, BriefingPurpose, BriefingQuote, BriefingRow, BriefingRowKind, DocKind,
    FirstOpen, Handoff, StopKind, TourStop,
};
use atlas_api::{ApiError, ErrorCode, NodeRef};
use atlas_graph::Graph;
#[cfg(test)]
use atlas_graph::Store;
use atlas_index::briefing as ix;

/// The file, in a repository's cache folder, that holds [`FirstOpen`].
pub const FIRST_OPEN_FILE: &str = "first-open.json";

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

/// The briefing of `graph`, the repository at `root`, with `history`.
/// `place` names a node for the interface (`None`: the node is not in the
/// graph, and the place is left out).
pub fn compute(
    graph: &Graph,
    root: &Path,
    history: &ix::HistoryInput,
    place: &dyn Fn(atlas_core::NodeId) -> Option<NodeRef>,
) -> Briefing {
    let read = |p: &atlas_core::RepoPath| ix::read_text(&p.to_os(root));
    let b = ix::build_briefing(&ix::BriefingInputs {
        graph,
        read: &read,
        history,
    });
    to_api(&b, place)
}

fn row_kind(k: ix::RowKind) -> Option<BriefingRowKind> {
    Some(match k {
        ix::RowKind::WhatThisIs => BriefingRowKind::WhatThisIs,
        ix::RowKind::Parts => BriefingRowKind::Parts,
        ix::RowKind::FrontDoor => BriefingRowKind::FrontDoor,
        ix::RowKind::Landmarks => BriefingRowKind::Landmarks,
        ix::RowKind::OutsideWorld => BriefingRowKind::OutsideWorld,
        ix::RowKind::WhereTheActionIs => BriefingRowKind::WhereTheActionIs,
        // Author names are personal data and CODEOWNERS is not read yet:
        // the row is never sent (m2-interface plan, story 29).
        ix::RowKind::WhoToAsk => return None,
        ix::RowKind::WatchOut => BriefingRowKind::WatchOut,
        ix::RowKind::BigPicture => BriefingRowKind::BigPicture,
        ix::RowKind::Boundaries => BriefingRowKind::Boundaries,
    })
}

fn stop_kind(k: ix::StopKind) -> StopKind {
    match k {
        ix::StopKind::City => StopKind::City,
        ix::StopKind::FrontDoor => StopKind::FrontDoor,
        ix::StopKind::OnePathThrough => StopKind::OnePathThrough,
        ix::StopKind::Heart => StopKind::Heart,
        ix::StopKind::OutsideWorld => StopKind::OutsideWorld,
        ix::StopKind::WhereNext => StopKind::WhereNext,
    }
}

fn doc_kind(k: ix::DocKind) -> DocKind {
    match k {
        ix::DocKind::Architecture => DocKind::Architecture,
        ix::DocKind::Contributing => DocKind::Contributing,
        ix::DocKind::Decisions => DocKind::Decisions,
        ix::DocKind::DocsFolder => DocKind::DocsFolder,
    }
}

/// The briefing in the interface's shape.
pub fn to_api(b: &ix::Briefing, place: &dyn Fn(atlas_core::NodeId) -> Option<NodeRef>) -> Briefing {
    let places = |refs: &[ix::text::NodeRef]| -> Vec<NodeRef> {
        refs.iter().filter_map(|r| place(r.id)).collect()
    };
    let quote = |q: &ix::Quote| -> Option<BriefingQuote> {
        Some(BriefingQuote {
            file: place(q.node.id)?,
            lines: q.lines,
            field: q.field.clone(),
            text: q.text.clone(),
            cut: q.cut,
        })
    };
    let lines =
        |s: &[ix::text::Sentence]| -> Vec<String> { s.iter().map(|s| s.text.clone()).collect() };
    let missing = |m: &Option<ix::Missing>| m.as_ref().map(|m| m.sentence.text.clone());
    let handoff = |h: &ix::Handoff| -> Option<Handoff> {
        Some(match h {
            ix::Handoff::Map => Handoff::Map,
            ix::Handoff::Code { node } => Handoff::Code {
                node: place(node.id)?,
            },
            ix::Handoff::ReadingOrder { from } => Handoff::ReadingOrder {
                from: place(from.id)?,
            },
            ix::Handoff::BlastRadius { node } => Handoff::BlastRadius {
                node: place(node.id)?,
            },
            ix::Handoff::Search { query } => Handoff::Search {
                query: query.clone(),
            },
            ix::Handoff::Timeline => Handoff::Timeline,
            ix::Handoff::LearningMode => Handoff::LearningMode,
        })
    };
    Briefing {
        short: b.short.iter().filter_map(|&k| row_kind(k)).collect(),
        rows: b
            .rows
            .iter()
            .filter_map(|r| {
                Some(BriefingRow {
                    kind: row_kind(r.kind)?,
                    quote: r.quote.as_ref().and_then(quote),
                    lines: lines(&r.sentences),
                    places: places(&r.nodes),
                    missing: missing(&r.missing),
                })
            })
            .collect(),
        purposes: b
            .purposes
            .iter()
            .filter_map(|p| {
                let (text, quoted) = match (&p.quote, &p.sentence) {
                    (Some(q), _) => (q.text.clone(), true),
                    (None, Some(s)) => (s.text.clone(), false),
                    (None, None) => return None,
                };
                Some(BriefingPurpose {
                    unit: place(p.node.id)?,
                    text,
                    quoted,
                })
            })
            .collect(),
        big_picture: b
            .big_picture
            .iter()
            .filter_map(|d| {
                Some(BriefingDoc {
                    kind: doc_kind(d.kind),
                    place: place(d.node.id)?,
                })
            })
            .collect(),
        tour: b
            .tour
            .iter()
            .map(|s| TourStop {
                kind: stop_kind(s.kind),
                camera: places(&s.camera),
                focus: places(&s.focus),
                lines: lines(&s.sentences),
                handoffs: s.handoff.iter().filter_map(handoff).collect(),
                missing: missing(&s.missing),
            })
            .collect(),
        missing: b.missing.iter().map(|m| m.sentence.text.clone()).collect(),
    }
}

/// The path of the first-open file of the repository at `root` under the
/// cache folder `cache_root`.
#[must_use]
pub fn first_open_path(cache_root: &Path, root: &Path) -> PathBuf {
    atlas_graph::location::repo_dir(cache_root, root).join(FIRST_OPEN_FILE)
}

/// What the user has seen of the first open; the default (nothing seen)
/// when the file is missing, unreadable or of a shape this version does
/// not know. Never an error.
#[must_use]
pub fn read_first_open(path: &Path) -> FirstOpen {
    /// The file's shape, every field optional, so an older file with fewer
    /// fields still reads.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct OnDisk {
        first_view_done: bool,
        tour: atlas_api::briefing::TourProgress,
        stop: u32,
    }
    impl Default for OnDisk {
        fn default() -> Self {
            let d = FirstOpen::default();
            OnDisk {
                first_view_done: d.first_view_done,
                tour: d.tour,
                stop: d.stop,
            }
        }
    }
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<OnDisk>(&b).ok())
        .map(|d| FirstOpen {
            first_view_done: d.first_view_done,
            tour: d.tour,
            stop: d.stop,
        })
        .unwrap_or_default()
}

/// Writes `seen` to `path`: to a temporary file of its own beside it, then
/// renamed, so a crash never leaves half a file. Writes are taken one at a
/// time, in the order they arrive: the tour records every step, and two
/// quick steps must not interleave.
pub fn write_first_open(path: &Path, seen: &FirstOpen) -> Result<(), ApiError> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let _turn = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = path
        .parent()
        .ok_or_else(|| internal("the first-open file has no folder"))?;
    std::fs::create_dir_all(dir).map_err(internal)?;
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
    let body = serde_json::to_vec(seen).map_err(internal)?;
    std::fs::write(&tmp, body).map_err(internal)?;
    std::fs::rename(&tmp, path).map_err(internal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::briefing::TourProgress;

    #[test]
    fn first_open_file_round_trips_and_defaults_when_missing_or_bad() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo").join(FIRST_OPEN_FILE);
        assert_eq!(read_first_open(&path), FirstOpen::default());
        let seen = FirstOpen {
            first_view_done: true,
            tour: TourProgress::Paused,
            stop: 2,
        };
        write_first_open(&path, &seen).unwrap();
        assert_eq!(read_first_open(&path), seen);
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            left,
            vec![std::ffi::OsString::from(FIRST_OPEN_FILE)],
            "no temporary file is left"
        );
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(read_first_open(&path), FirstOpen::default());
        // An older file with fewer fields keeps what it has.
        std::fs::write(&path, br#"{"tour":"done"}"#).unwrap();
        assert_eq!(read_first_open(&path).tour, TourProgress::Done);
        // A newer one with a value this version does not know: not seen.
        std::fs::write(&path, br#"{"tour":"somethingNew"}"#).unwrap();
        assert_eq!(read_first_open(&path), FirstOpen::default());
    }

    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let target = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy_tree(&e.path(), &target);
            } else {
                std::fs::copy(e.path(), target).unwrap();
            }
        }
    }

    /// The fixture repository indexed with links into a cache folder laid
    /// out as the app lays it out.
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, Store) {
        use std::sync::atomic::AtomicBool;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("fixture-repo");
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        copy_tree(&manifest.join("../../testdata/fixture-repo"), &root);
        let cache = tmp.path().join("cache");
        let index =
            atlas_graph::location::index_path(&atlas_graph::location::repo_dir(&cache, &root));
        std::fs::create_dir_all(index.parent().unwrap()).unwrap();
        let mut store = Store::create(&index).unwrap();
        atlas_index::index_cold(
            &atlas_index::IndexOptions {
                threads: 2,
                refs: true,
                ..atlas_index::IndexOptions::new(&root)
            },
            &mut store,
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        atlas_index::index_links(
            &atlas_index::LinkOptions {
                threads: 2,
                ..atlas_index::LinkOptions::new()
            },
            &mut store,
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        (tmp, root, cache, store)
    }

    #[test]
    fn the_fixture_briefing_has_the_short_form_six_stops_and_no_who_to_ask() {
        let (_tmp, root, cache, store) = fixture();
        let graph = std::sync::Arc::new(Graph::load(&store, atlas_graph::Load::Structure).unwrap());
        let nodes = super::super::nodes::RepoNodes::new(root.clone(), graph);
        let b = nodes.briefing_in(Some(&cache)).unwrap();
        // The same words as atlas-index's own briefing of the store.
        let full = ix::briefing(&store).unwrap();
        assert_eq!(
            b.short,
            vec![
                BriefingRowKind::WhatThisIs,
                BriefingRowKind::Parts,
                BriefingRowKind::FrontDoor
            ]
        );
        assert_eq!(
            b.rows.len(),
            full.rows.len() - 1,
            "every row but who to ask"
        );
        let who = full
            .rows
            .iter()
            .find(|r| r.kind == ix::RowKind::WhoToAsk)
            .unwrap();
        for line in who.sentences.iter().map(|s| &s.text) {
            assert!(
                !b.rows.iter().any(|r| r.lines.contains(line)),
                "the who-to-ask row's words must not reach the interface: {line}"
            );
        }
        for (mine, theirs) in b
            .rows
            .iter()
            .zip(full.rows.iter().filter(|r| r.kind != ix::RowKind::WhoToAsk))
        {
            let words: Vec<&str> = theirs.sentences.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(mine.lines, words, "{:?}", mine.kind);
            assert_eq!(mine.places.len(), theirs.nodes.len(), "{:?}", mine.kind);
        }
        let what = &b.rows[0];
        assert_eq!(what.kind, BriefingRowKind::WhatThisIs);
        let q = what.quote.as_ref().expect("the README's first paragraph");
        assert_eq!(q.file.path.as_deref(), Some("README.md"));
        // The fixture declares no outside package: that stop is left out
        // (#579).
        let kinds: Vec<StopKind> = b.tour.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            vec![
                StopKind::City,
                StopKind::FrontDoor,
                StopKind::OnePathThrough,
                StopKind::Heart,
                StopKind::WhereNext
            ]
        );
        assert!(b.tour.iter().all(|s| s.focus.len() <= ix::STOP_NODES));
        assert!(!b.purposes.is_empty());
        // No history stored for the fixture: said once.
        assert_eq!(b.missing.len(), full.missing.len());
        // Asked again, the same answer.
        assert_eq!(b, nodes.briefing_in(Some(&cache)).unwrap());
    }

    #[test]
    fn a_briefing_without_an_index_file_comes_from_the_graph_in_memory() {
        let (_tmp, root, _cache, store) = fixture();
        let graph = std::sync::Arc::new(Graph::load(&store, atlas_graph::Load::Structure).unwrap());
        let nodes = super::super::nodes::RepoNodes::new(root, graph);
        let other = tempfile::tempdir().unwrap();
        let b = nodes.briefing_in(Some(other.path())).unwrap();
        assert_eq!(b.tour.len(), 5);
        assert!(!b.missing.is_empty(), "history is said to be missing");
    }

    /// `get_briefing`'s work on a test repository (`ATLAS_TEST_REPOS`,
    /// `ATLAS_BRIEFING_REPOS`, default django): cold index with links into a
    /// temporary cache, then the briefing read from the store, converted
    /// and encoded as the command does, five times. Prints times and sizes.
    #[test]
    #[ignore = "needs ATLAS_TEST_REPOS; run with --release --nocapture"]
    fn measure_get_briefing_on_test_repositories() {
        use std::sync::atomic::AtomicBool;
        use std::time::Instant;
        let Ok(repos) = std::env::var("ATLAS_TEST_REPOS") else {
            println!("skipped: ATLAS_TEST_REPOS is not set");
            return;
        };
        let names = std::env::var("ATLAS_BRIEFING_REPOS").unwrap_or_else(|_| "django".into());
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        for name in names.split(',') {
            let root = Path::new(&repos).join(name);
            if !root.is_dir() {
                println!("{name}: skipped, not fetched");
                continue;
            }
            let cache = tempfile::tempdir().unwrap();
            let index = atlas_graph::location::index_path(&atlas_graph::location::repo_dir(
                cache.path(),
                &root,
            ));
            std::fs::create_dir_all(index.parent().unwrap()).unwrap();
            let mut store = Store::create(&index).unwrap();
            atlas_index::index_cold(
                &atlas_index::IndexOptions {
                    threads,
                    refs: true,
                    ..atlas_index::IndexOptions::new(&root)
                },
                &mut store,
                &|_| {},
                &AtomicBool::new(false),
            )
            .unwrap();
            atlas_index::index_links(
                &atlas_index::LinkOptions {
                    threads,
                    ..atlas_index::LinkOptions::new()
                },
                &mut store,
                &|_| {},
                &AtomicBool::new(false),
            )
            .unwrap();
            let graph =
                std::sync::Arc::new(Graph::load(&store, atlas_graph::Load::Structure).unwrap());
            drop(store);
            let nodes = super::super::nodes::RepoNodes::new(root.clone(), graph);
            let mut ms = Vec::new();
            let mut bytes = 0;
            for _ in 0..5 {
                let t = Instant::now();
                let b = nodes.briefing_in(Some(cache.path())).unwrap();
                bytes = crate::api::briefing_frame_len(&b);
                ms.push(t.elapsed().as_secs_f64() * 1e3);
            }
            ms.sort_by(f64::total_cmp);
            println!(
                "{name}: get_briefing median {:.1} ms, max {:.1} ms over 5 calls, frame {bytes} bytes, {threads} threads for the index",
                ms[2], ms[4]
            );
        }
    }

    #[test]
    fn writes_from_many_threads_leave_one_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FIRST_OPEN_FILE);
        std::thread::scope(|s| {
            for i in 0..16u32 {
                let path = &path;
                s.spawn(move || {
                    let seen = FirstOpen {
                        first_view_done: true,
                        tour: TourProgress::Paused,
                        stop: i,
                    };
                    write_first_open(path, &seen).unwrap();
                });
            }
        });
        let got = read_first_open(&path);
        assert_eq!(
            got.tour,
            TourProgress::Paused,
            "a whole file, not the default"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn first_open_path_is_in_the_cache_never_the_repository() {
        let cache = Path::new("/cache");
        let root = Path::new("/work/repo");
        let p = first_open_path(cache, root);
        assert!(p.starts_with(cache), "{}", p.display());
        assert!(!p.starts_with(root));
        assert!(p.ends_with(FIRST_OPEN_FILE));
    }
}
