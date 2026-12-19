//! Opening a generated repository headless with the real index pipeline
//! (#125): no window, the main thread's side driven by hand. A folder
//! without git reaches Ready, the second open is warm and parses nothing,
//! and nothing inside the folder is written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use atlas_api::{IndexPhase, LensId};
use atlas_app::repo::labels::{apply_scene, clear_scene};
use atlas_app::repo::pipeline::ColdIndex;
use atlas_app::repo::{
    OpenMode, OpenRepo, OpenTiming, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT, validate_root,
};
use atlas_render::{MapCamera, MapRenderer, PhysicalSize, RenderTarget, Renderer, RendererOptions};
use atlas_scene::diff::SceneDiff;
use atlas_scene::{LabelKind, SceneStage};

/// A small mixed repository: Rust, Python and a README, in three folders.
fn fixture(root: &Path) {
    for d in 0..3 {
        let dir = root.join(format!("pkg{d}"));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..4 {
            std::fs::write(
                dir.join(format!("m{f}.rs")),
                format!(
                    "// module {f}\npub struct S{f} {{ x: u32 }}\n\nimpl S{f} {{\n    pub fn get(&self) -> u32 {{\n        self.x\n    }}\n}}\n\npub fn f{f}() -> u32 {{\n    {f}\n}}\n"
                ),
            )
            .unwrap();
            std::fs::write(
                dir.join(format!("p{f}.py")),
                format!("def g{f}():\n    return {f}\n\nclass C{f}:\n    pass\n"),
            )
            .unwrap();
        }
    }
    std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
}

/// Every path under `root`, with size and modification time for files.
/// A folder's own time is left out: NTFS may update it lazily after the
/// fixture is written; an entry added or removed shows up as a path.
fn listing(root: &Path) -> BTreeMap<PathBuf, Option<(u64, SystemTime)>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            let meta = e.metadata().unwrap();
            if meta.is_dir() {
                stack.push(e.path());
                out.insert(e.path(), None);
            } else {
                out.insert(e.path(), Some((meta.len(), meta.modified().unwrap())));
            }
        }
    }
    out
}

struct Seen {
    phases: Vec<IndexPhase>,
    stages: Vec<SceneStage>,
    floors: bool,
    ready: Option<OpenTiming>,
}

fn open_until_ready(root: &Path, cache: &Path) -> (OpenRepo, Seen) {
    let options = RepoOptions {
        cache_root: cache.to_path_buf(),
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live: Arc::new(atlas_app::repo::live::NoLive),
    };
    let mut repo = OpenRepo::open(validate_root(root).unwrap(), options, Arc::new(|| {})).unwrap();
    let mut seen = Seen {
        phases: Vec::new(),
        stages: Vec::new(),
        floors: false,
        ready: None,
    };
    let end = Instant::now() + Duration::from_secs(60);
    // The Ready notice and the last index state are separate updates; wait
    // for both.
    while seen.ready.is_none() || seen.phases.last() != Some(&IndexPhase::Ready) {
        assert!(Instant::now() < end, "not ready: {:?}", seen.phases);
        repo.drain(|u| match u {
            RepoUpdate::Index(s) => {
                assert_ne!(s.phase, IndexPhase::Error, "{:?}", s.error);
                seen.phases.push(s.phase);
            }
            RepoUpdate::Scene(b, _) => {
                for d in &b.diffs {
                    match d {
                        SceneDiff::Stage(s) => seen.stages.push(*s),
                        SceneDiff::Floors { .. } => seen.floors = true,
                        _ => {}
                    }
                }
            }
            RepoUpdate::Ready { timing, .. } => seen.ready = Some(timing),
            _ => {}
        });
        std::thread::sleep(Duration::from_millis(5));
    }
    (repo, seen)
}

#[test]
fn a_folder_without_git_opens_cold_then_warm_and_is_never_written() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fixture");
    let cache = tmp.path().join("cache");
    fixture(&root);
    let before = listing(&root);

    let (repo, seen) = open_until_ready(&root, &cache);
    let cold = seen.ready.unwrap();
    eprintln!("{}", cold.line());
    assert_eq!(cold.mode, OpenMode::Cold);
    assert_eq!(cold.files, 25);
    assert!(cold.files_parsed >= 24, "{} parsed", cold.files_parsed);
    assert_eq!(seen.phases.first(), Some(&IndexPhase::Indexing));
    assert_eq!(seen.phases.last(), Some(&IndexPhase::Ready));
    for s in [
        SceneStage::Ground,
        SceneStage::Plots,
        SceneStage::Buildings,
        SceneStage::Measured,
    ] {
        assert!(seen.stages.contains(&s), "{s:?} in {:?}", seen.stages);
    }
    assert!(seen.floors, "symbols became floors");
    assert!(repo.session.shutdown(SHUTDOWN_LIMIT));

    let (repo, seen) = open_until_ready(&root, &cache);
    let warm = seen.ready.unwrap();
    eprintln!("{}", warm.line());
    assert_eq!(warm.mode, OpenMode::Warm);
    assert_eq!(warm.files_parsed, 0);
    assert_eq!(warm.files, 25);
    assert!(warm.line().contains("mode=warm"));
    assert!(seen.floors);
    assert!(repo.session.shutdown(SHUTDOWN_LIMIT));

    let after = listing(&root);
    let changed: Vec<_> = before
        .iter()
        .filter(|(p, v)| after.get(*p) != Some(v))
        .map(|(p, _)| p.clone())
        .chain(after.keys().filter(|p| !before.contains_key(*p)).cloned())
        .collect();
    assert!(
        changed.is_empty(),
        "the opened folder was touched: {changed:?}"
    );
}

/// SDD 21, #137: a folder with no files reaches Ready with zero files and a
/// city of one empty plot, so the map is never blank and the page can show
/// the drop target over it.
#[test]
fn an_empty_folder_is_ready_with_zero_files_and_one_plot() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("empty");
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(&root).unwrap();

    let options = RepoOptions {
        cache_root: cache,
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live: Arc::new(atlas_app::repo::live::NoLive),
    };
    let mut repo = OpenRepo::open(validate_root(&root).unwrap(), options, Arc::new(|| {})).unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    let (mut ready, mut last, mut extent) = (None, None, None);
    while ready.is_none() || last != Some(IndexPhase::Ready) {
        assert!(Instant::now() < end, "not ready");
        repo.drain(|u| match u {
            RepoUpdate::Index(s) => {
                assert_ne!(s.phase, IndexPhase::Error, "{:?}", s.error);
                if s.phase == IndexPhase::Ready {
                    ready = Some(s.done);
                }
                last = Some(s.phase);
            }
            RepoUpdate::City { extent: e, .. } => extent = Some(e),
            _ => {}
        });
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ready, Some(0), "zero files");
    let (w, h) = extent.expect("the city's extent was sent");
    eprintln!("empty folder: extent {w}x{h}");
    assert!(w >= 1 && h >= 1, "one plot of ground, not nothing");
    assert!(repo.session.shutdown(SHUTDOWN_LIMIT));
}

/// #422: a Rust crate whose files call each other. The city is Ready
/// first; the live index then finds the connections and they are measured.
/// A warm open shows the stored connections at Ready and keeps them.
#[test]
fn connections_follow_the_city_and_load_again_warm() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("linked");
    let cache = tmp.path().join("cache");
    let src = root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"linked\"\n").unwrap();
    std::fs::write(
        src.join("lib.rs"),
        "pub mod a;\npub mod b;\npub mod util;\n",
    )
    .unwrap();
    std::fs::write(src.join("util.rs"), "pub fn helper() -> u32 {\n    1\n}\n").unwrap();
    for m in ["a", "b"] {
        std::fs::write(
            src.join(format!("{m}.rs")),
            format!("use crate::util::helper;\n\npub fn {m}() -> u32 {{\n    helper()\n}}\n"),
        )
        .unwrap();
    }
    let open = |root: &Path| {
        let options = RepoOptions {
            cache_root: cache.clone(),
            pipeline: Arc::new(ColdIndex { threads: 2 }),
            lens: LensId::Structure,
            theme: atlas_api::Theme::Night,
            live: Arc::new(atlas_app::repo::live::Watching {
                threads: 2,
                links: true,
                history: false,
            }),
        };
        let mut repo =
            OpenRepo::open(validate_root(root).unwrap(), options, Arc::new(|| {})).unwrap();
        let (mut ready, mut at_ready, mut links) = (None, None, Vec::new());
        let mut nodes = None;
        // Linux CI requires lavapipe. Exercise the shell's actual receiver
        // without a window or a wall-clock-dependent placement cutoff.
        let required = std::env::var("ATLAS_REQUIRE_ADAPTER").as_deref() == Ok("1");
        let mut map = required.then(|| {
            let renderer = Renderer::new_blocking(
                RenderTarget::Offscreen,
                PhysicalSize::new(1280, 720),
                RendererOptions::default(),
            )
            .unwrap();
            let mut map = MapRenderer::new(renderer);
            map.set_label_steps(Some(u32::MAX));
            map
        });
        let end = Instant::now() + Duration::from_secs(60);
        let done = |l: &Vec<atlas_app::repo::LinksUpdate>| {
            l.last().is_some_and(|l: &atlas_app::repo::LinksUpdate| {
                l.measures_current && l.phase == atlas_api::LinksPhase::Ready
            })
        };
        while ready.is_none() || !done(&links) {
            assert!(Instant::now() < end, "not ready: {links:?}");
            repo.drain(|u| match u {
                RepoUpdate::Index(s) => {
                    assert_ne!(s.phase, IndexPhase::Error, "{:?}", s.error);
                    assert_ne!(s.stage, Some(atlas_api::IndexStage::Resolve));
                }
                RepoUpdate::Ready { timing, nodes: n } => {
                    ready = Some(timing);
                    nodes = Some(n);
                }
                RepoUpdate::Nodes(n) => nodes = Some(n),
                RepoUpdate::Scene(batch, source) => {
                    if let Some(map) = &mut map {
                        apply_scene(map, &batch, source, 0.0).unwrap();
                    }
                }
                RepoUpdate::Links(l) => {
                    if ready.is_some() && at_ready.is_none() {
                        at_ready = Some(l.phase);
                    }
                    links.push(l);
                }
                _ => {}
            });
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(repo.session.shutdown(SHUTDOWN_LIMIT));
        // Both a late cold measurement and the warm scene must point at
        // the real callee's name and id, before any edit to the repository.
        let nodes = nodes.unwrap();
        if let Some(mut map) = map {
            let util = nodes.file_id_by_path("src/util.rs").unwrap();
            let camera = MapCamera {
                distance: 300.0,
                ..MapCamera::default()
            };
            map.frame(&camera, 500.0);
            map.frame(&camera, 800.0);
            assert!(map.labels().len() <= 60);
            let label = map
                .labels()
                .iter()
                .find(|l| l.key.id == util.0 && l.key.kind == LabelKind::Landmark)
                .expect("util.rs landmark");
            assert_eq!(label.text, "util.rs");
            assert!(label.alpha > 0.0);
            clear_scene(&mut map);
            assert!(map.labels().is_empty());
        }
        (ready.unwrap(), at_ready.unwrap(), links, nodes)
    };
    let (cold, at_ready, links, _) = open(&root);
    eprintln!("{}", cold.line());
    assert_eq!(cold.mode, OpenMode::Cold);
    assert_eq!(
        at_ready,
        atlas_api::LinksPhase::Resolving,
        "Ready came first"
    );
    let edges = links.last().unwrap().edges;
    assert!(edges >= 2, "a and b use util: {edges} edges");

    let (warm, at_ready, links, nodes) = open(&root);
    eprintln!("{}", warm.line());
    assert_eq!(warm.mode, OpenMode::Warm);
    assert_eq!(warm.files_parsed, 0);
    assert_eq!(at_ready, atlas_api::LinksPhase::Ready, "stored connections");
    assert_eq!(links.last().unwrap().edges, edges);

    // #423: the connection and tool queries read the app's graph and index.
    use atlas_app::repo::queries::Query;
    let util = nodes
        .file_id_by_path("src/util.rs")
        .expect("util.rs in the graph");
    let (meta, rows) = nodes
        .link_query_in(Some(&cache), &Query::Connections { node: util })
        .unwrap();
    let callers: std::collections::BTreeSet<&str> = rows
        .iter()
        .filter(|r| r.direction == Some(atlas_api::links::Direction::In))
        .map(|r| r.path.as_str())
        .collect();
    assert!(
        callers.contains("src/a.rs") && callers.contains("src/b.rs"),
        "{meta:?} {rows:?}"
    );
    let (_, blast) = nodes
        .link_query_in(
            Some(&cache),
            &Query::BlastRadius {
                node: util,
                depth: 2,
                include_possible: false,
            },
        )
        .unwrap();
    assert!(
        blast.iter().any(|r| r.path == "src/a.rs" && r.depth == 1),
        "{blast:?}"
    );
    let (_, unused) = nodes
        .link_query_in(
            Some(&cache),
            &Query::Unused {
                include_possible: true,
            },
        )
        .unwrap();
    assert!(unused.iter().all(|r| r.path != "src/util.rs"), "{unused:?}");
}

/// #454: highways come after the buildings once the connections are found,
/// at Modules level, and a save that adds an import between two modules
/// adds a highway.
#[test]
fn a_save_that_adds_an_import_adds_a_highway() {
    use atlas_scene::ribbons::Grain;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("roads");
    let cache = tmp.path().join("cache");
    let src = root.join("src");
    for d in ["net", "store"] {
        std::fs::create_dir_all(src.join(d)).unwrap();
    }
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"roads\"\n").unwrap();
    std::fs::write(src.join("lib.rs"), "pub mod net;\npub mod store;\n").unwrap();
    std::fs::write(src.join("net/mod.rs"), "pub mod client;\n").unwrap();
    std::fs::write(src.join("store/mod.rs"), "pub mod db;\n").unwrap();
    std::fs::write(
        src.join("store/db.rs"),
        "pub fn open() -> u32 {\n    1\n}\n",
    )
    .unwrap();
    let client = src.join("net/client.rs");
    std::fs::write(&client, "pub fn get() -> u32 {\n    2\n}\n").unwrap();
    let options = RepoOptions {
        cache_root: cache,
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live: Arc::new(atlas_app::repo::live::Watching {
            threads: 2,
            links: true,
            history: false,
        }),
    };
    let mut repo = OpenRepo::open(validate_root(&root).unwrap(), options, Arc::new(|| {})).unwrap();
    repo.set_grain(Some(Grain::Module));
    let mut ready = false;
    let mut early = false;
    let mut live = false;
    let mut shown: Option<atlas_app::repo::ribbons::RibbonsShown> = None;
    let mut links_ready = false;
    let mut step = |repo: &mut OpenRepo,
                    shown: &mut Option<atlas_app::repo::ribbons::RibbonsShown>,
                    ready: &mut bool,
                    live: &mut bool,
                    links_ready: &mut bool| {
        repo.drain(|u| match u {
            RepoUpdate::Index(s) => assert_ne!(s.phase, IndexPhase::Error, "{:?}", s.error),
            RepoUpdate::Ready { .. } => *ready = true,
            RepoUpdate::Live(l) => *live |= l.on,
            RepoUpdate::Links(l) => {
                *links_ready = l.phase == atlas_api::LinksPhase::Ready && l.measures_current;
            }
            RepoUpdate::Ribbons(r) => {
                early |= !*ready;
                *shown = Some(r);
            }
            _ => {}
        });
        std::thread::sleep(Duration::from_millis(5));
    };
    let end = Instant::now() + Duration::from_secs(60);
    while !(ready && live && links_ready && shown.as_ref().is_some_and(|s| !s.ribbons.is_empty())) {
        assert!(Instant::now() < end, "no highways: {shown:?}");
        step(
            &mut repo,
            &mut shown,
            &mut ready,
            &mut live,
            &mut links_ready,
        );
    }
    let before = shown.as_ref().unwrap().ribbons.len();
    assert_eq!(shown.as_ref().unwrap().grain, Some(Grain::Module));
    // net/client.rs now imports from the store module. Quiet again only
    // once the save's connections are measured.
    links_ready = false;
    std::fs::write(
        &client,
        "use crate::store::db::open;\n\npub fn get() -> u32 {\n    open() + 2\n}\n",
    )
    .unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while shown.as_ref().unwrap().ribbons.len() <= before {
        assert!(
            Instant::now() < end,
            "no new highway: {before} before, {shown:?}"
        );
        step(
            &mut repo,
            &mut shown,
            &mut ready,
            &mut live,
            &mut links_ready,
        );
    }
    // Close once the live index is quiet (links found and measured), as the
    // connections test does: a close in the middle of an update may take
    // longer than the limit on a slow runner.
    let end = Instant::now() + Duration::from_secs(60);
    while !links_ready {
        assert!(
            Instant::now() < end,
            "the save's connections were not measured"
        );
        step(
            &mut repo,
            &mut shown,
            &mut ready,
            &mut live,
            &mut links_ready,
        );
    }
    assert!(!early, "highways came before the city was ready");
    assert!(repo.session.shutdown(SHUTDOWN_LIMIT));
}

/// #443: the git history and blame are read after the city is Ready, with
/// the connections out of the way, and the status says when each part is
/// done. Authors are invented (example.invalid); a warm open finds the
/// stored history up to date.
#[test]
fn history_follows_the_city_and_is_read_in_the_background() {
    use atlas_api::HistoryPhase as P;
    let git = |dir: &Path, who: &str, n: i64, args: &[&str]| {
        let date = format!("@{} +0000", 1_700_000_000 + n * 86_400);
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", who)
            .env(
                "GIT_AUTHOR_EMAIL",
                format!("{}@example.invalid", who.replace(' ', "")),
            )
            .env("GIT_COMMITTER_NAME", who)
            .env(
                "GIT_COMMITTER_EMAIL",
                format!("{}@example.invalid", who.replace(' ', "")),
            )
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .output();
        match out {
            Ok(o) => assert!(o.status.success(), "git {args:?}: {o:?}"),
            Err(_) => eprintln!("skipped: no git binary"),
        }
    };
    if std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: no git binary");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("hist");
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(root.join("src")).unwrap();
    git(&root, "Author A", 0, &["init", "-q"]);
    for i in 0..4 {
        std::fs::write(
            root.join(format!("src/f{i}.rs")),
            format!("fn f{i}() {{}}\n"),
        )
        .unwrap();
    }
    git(&root, "Author A", 0, &["add", "-A"]);
    git(&root, "Author A", 0, &["commit", "-q", "-m", "one"]);
    std::fs::write(root.join("src/f0.rs"), "fn f0() {}\nfn g() {}\n").unwrap();
    git(&root, "Author B", 1, &["add", "-A"]);
    git(&root, "Author B", 1, &["commit", "-q", "-m", "two"]);

    let open = |root: &Path| {
        let options = RepoOptions {
            cache_root: cache.clone(),
            pipeline: Arc::new(ColdIndex { threads: 2 }),
            lens: LensId::Structure,
            theme: atlas_api::Theme::Night,
            live: Arc::new(atlas_app::repo::live::Watching {
                threads: 2,
                links: true,
                history: true,
            }),
        };
        let mut repo =
            OpenRepo::open(validate_root(root).unwrap(), options, Arc::new(|| {})).unwrap();
        let (mut ready, mut history, mut before_ready) = (false, Vec::new(), 0);
        let end = Instant::now() + Duration::from_secs(60);
        while !history
            .last()
            .is_some_and(|h: &atlas_app::repo::HistoryUpdate| h.phase == P::Ready)
        {
            assert!(Instant::now() < end, "not done: {history:?}");
            repo.drain(|u| match u {
                RepoUpdate::Index(s) => assert_ne!(s.phase, IndexPhase::Error, "{:?}", s.error),
                RepoUpdate::Ready { .. } => ready = true,
                RepoUpdate::History(h) => {
                    if !ready && h.phase != P::Off {
                        before_ready += 1;
                    }
                    history.push(h);
                }
                _ => {}
            });
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(repo.session.shutdown(SHUTDOWN_LIMIT));
        (before_ready, history)
    };
    let (before_ready, history) = open(&root);
    assert_eq!(before_ready, 0, "the city came first");
    let last = history.last().unwrap();
    assert_eq!(last.commits, 2);
    assert!(last.complete);
    assert_eq!(last.oldest_time, Some(1_700_000_000.0));
    assert!(last.data_changed);
    assert!(history.iter().any(|h| h.phase == P::Reading));
    assert!(
        history
            .iter()
            .any(|h| h.phase == P::Blaming && h.blame_total >= 4),
        "{history:?}"
    );

    // Warm: the stored history is current; it still ends Ready.
    let (before_ready, history) = open(&root);
    assert_eq!(before_ready, 0);
    let last = history.last().unwrap();
    assert!(last.complete);
    assert!(!last.data_changed, "nothing new to show: {last:?}");
}

/// Runs git in `dir` as the invented author `who` (example.invalid), with
/// the commit dated `time` (seconds since the epoch). `false` when there is
/// no git binary.
fn git_as(dir: &Path, who: &str, time: i64, args: &[&str]) -> bool {
    let date = format!("@{time} +0000");
    let mail = format!("{}@example.invalid", who.replace(' ', ""));
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", who)
        .env("GIT_AUTHOR_EMAIL", &mail)
        .env("GIT_COMMITTER_NAME", who)
        .env("GIT_COMMITTER_EMAIL", &mail)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output();
    match out {
        Ok(o) => {
            assert!(o.status.success(), "git {args:?}: {o:?}");
            true
        }
        Err(_) => false,
    }
}

/// #558: the Git lenses on a generated repository with invented authors.
/// Owners names the authors with the most lines, Knowledge risk and Age
/// have values, and switching the time window changes what Churn counts.
#[test]
fn git_lenses_follow_the_history_and_the_time_window() {
    use atlas_api::{HistoryPhase as P, LensInfo, LensScale, TimeWindow};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("hist");
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let now = atlas_app::repo::windows::now();
    let day = 86_400;
    if !git_as(&root, "Author A", now - 200 * day, &["init", "-q"]) {
        eprintln!("skipped: no git binary");
        return;
    }
    for i in 0..4 {
        std::fs::write(
            root.join(format!("src/f{i}.rs")),
            format!("fn f{i}() {{}}\n"),
        )
        .unwrap();
    }
    git_as(&root, "Author A", now - 200 * day, &["add", "-A"]);
    git_as(
        &root,
        "Author A",
        now - 200 * day,
        &["commit", "-q", "-m", "one"],
    );
    for i in 0..2 {
        std::fs::write(
            root.join(format!("src/f{i}.rs")),
            format!("fn f{i}() {{}}\nfn g{i}() {{}}\nfn h{i}() {{}}\n"),
        )
        .unwrap();
    }
    git_as(&root, "Author B", now - 10 * day, &["add", "-A"]);
    git_as(
        &root,
        "Author B",
        now - 10 * day,
        &["commit", "-q", "-m", "two"],
    );

    let options = RepoOptions {
        cache_root: cache.clone(),
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Churn,
        theme: atlas_api::Theme::Night,
        live: Arc::new(atlas_app::repo::live::Watching {
            threads: 2,
            links: false,
            history: true,
        }),
    };
    let mut repo = OpenRepo::open(validate_root(&root).unwrap(), options, Arc::new(|| {})).unwrap();
    let mut lenses: Vec<Vec<LensInfo>> = Vec::new();
    let mut done = false;
    let mut told = 0;
    let mut wait = |repo: &mut OpenRepo, what: &str, ok: &dyn Fn(&[LensInfo]) -> bool| {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            repo.drain(|u| match u {
                RepoUpdate::Index(s) => assert_ne!(s.phase, IndexPhase::Error, "{:?}", s.error),
                RepoUpdate::History(h) => done |= h.phase == P::Ready,
                // The page fetches the lens list again when told: the
                // newest legends must be followed by it.
                RepoUpdate::GitValues => told = lenses.len(),
                RepoUpdate::Lenses(l) => lenses.push(l),
                _ => {}
            });
            if done && told == lenses.len() && lenses.last().is_some_and(|l| ok(l)) {
                return lenses.last().unwrap().clone();
            }
            assert!(Instant::now() < end, "{what}: {:?}", lenses.last());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let scale = |l: &[LensInfo], id: LensId| l.iter().find(|i| i.id == id).unwrap().scale.clone();
    let churn_max = |l: &[LensInfo]| match scale(l, LensId::Churn) {
        LensScale::Sequential { max, .. } => max,
        s => panic!("{s:?}"),
    };
    let owners = |l: &[LensInfo]| match scale(l, LensId::Owners) {
        LensScale::Classes { classes } => classes
            .iter()
            .map(|c| (c.name.clone(), c.files))
            .collect::<Vec<_>>(),
        s => panic!("{s:?}"),
    };

    // Blame read: B owns the two files it rewrote, A the other two; B
    // ranks first on lines.
    let l = wait(&mut repo, "owners", &|l| {
        owners(l).first().is_some_and(|o| o.0 == "Author B")
    });
    assert_eq!(
        owners(&l),
        [
            ("Author B".to_owned(), 2),
            ("Author A".to_owned(), 2),
            ("Others".to_owned(), 0),
            ("Not blamed".to_owned(), 0)
        ]
    );
    // 90 days: only B's commit.
    assert_eq!(churn_max(&l), 1.0);
    let LensScale::TwoHue { max, unit, .. } = scale(&l, LensId::KnowledgeRisk) else {
        panic!()
    };
    assert_eq!((max, unit.as_str()), (100.0, "% of lines by one person"));
    let LensScale::Sequential { min, max, .. } = scale(&l, LensId::Age) else {
        panic!()
    };
    assert!(
        (9.0..=11.0).contains(&min) && (199.0..=201.0).contains(&max),
        "{min} {max}"
    );

    // All time: f0 and f1 were committed twice.
    repo.set_time_window(TimeWindow::All);
    let l = wait(&mut repo, "all time", &|l| churn_max(l) == 2.0);
    assert_eq!(churn_max(&l), 2.0);
    // 30 days: B's commit again.
    repo.set_time_window(TimeWindow::Days30);
    wait(&mut repo, "30 days", &|l| churn_max(l) == 1.0);
    assert!(repo.session.shutdown(SHUTDOWN_LIMIT));
}
