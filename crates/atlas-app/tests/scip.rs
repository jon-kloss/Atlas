//! A SCIP index for the open repository (#457), headless, on the small
//! Rust fixture of `atlas-resolve` and the index made from it: the request
//! of `--scip` is remembered in the cache folder, the live index imports it
//! in the background, and the status mirrored with the connections says how
//! many documents were used. Only the committed index file is read: no
//! indexer runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_api::{IndexPhase, LensId, LinksPhase, ScipPhase, ScipStatus};
use atlas_app::repo::live::Watching;
use atlas_app::repo::pipeline::ColdIndex;
use atlas_app::repo::{OpenRepo, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT, scip, validate_root};

const LIMIT: Duration = Duration::from_secs(60);

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../atlas-resolve/tests/fixtures/scip/rust")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else if e.file_name() != "index.scip" {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// Opens `root` with links and waits until the live index is on, the
/// connections are ready and the SCIP status is in `want`. Returns it.
fn open_and_wait(root: &Path, cache: &Path, want: &[ScipPhase]) -> Option<ScipStatus> {
    let options = RepoOptions {
        cache_root: cache.to_path_buf(),
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live: Arc::new(Watching {
            threads: 2,
            links: true,
            history: false,
        }),
    };
    let mut repo = OpenRepo::open(root.to_path_buf(), options, Arc::new(|| {})).unwrap();
    let end = Instant::now() + LIMIT;
    let (mut ready, mut live, mut links) = (false, false, None);
    loop {
        repo.drain(|u| match u {
            RepoUpdate::Index(s) => ready = s.phase == IndexPhase::Ready,
            RepoUpdate::Live(l) => live = l.on,
            RepoUpdate::Links(l) => links = Some(l.phase),
            _ => {}
        });
        let status = scip::status();
        let settled = match &status {
            Some(s) => want.contains(&s.phase),
            None => want.is_empty(),
        };
        if ready && live && links == Some(LinksPhase::Ready) && settled {
            assert!(repo.session.shutdown(SHUTDOWN_LIMIT), "the session stopped");
            return status;
        }
        assert!(Instant::now() < end, "timed out: {links:?} {status:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One test: the status slot is process-wide.
#[test]
fn a_scip_index_is_remembered_imported_and_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let cache = tmp.path().join("cache");
    copy_tree(&fixture(), &root);
    let root = validate_root(&root).unwrap();
    let index = scip::check_file(&fixture().join("index.scip")).unwrap();

    // As `--scip` asks: remembered for this repository, then used.
    scip::request(Some(root.clone()), Some(index.clone()));
    let s = open_and_wait(&root, &cache, &[ScipPhase::Used]).expect("a status");
    assert_eq!(s.file, "index.scip");
    assert!(s.used >= 2 && s.stale == 0 && s.reason.is_none(), "{s:?}");
    assert_eq!(scip::remembered(&cache, &root), Some(index.clone()));
    assert!(
        !root.join(scip::REMEMBERED).exists(),
        "nothing in the repository"
    );

    // Opened again with no request: the remembered index is used.
    let s = open_and_wait(&root, &cache, &[ScipPhase::Used]).expect("a status");
    assert!(s.used >= 2, "{s:?}");

    // The remembered file goes away: the next open says so in the status
    // and the connections are the resolver's; the open does not fail.
    let copy = tmp.path().join("copy.scip");
    std::fs::copy(&index, &copy).unwrap();
    scip::request(None, Some(scip::check_file(&copy).unwrap()));
    open_and_wait(&root, &cache, &[ScipPhase::Used]).expect("a status");
    std::fs::remove_file(&copy).unwrap();
    let s = open_and_wait(&root, &cache, &[ScipPhase::Refused]).expect("a status");
    assert!(
        s.reason.as_deref().unwrap().contains("cannot read"),
        "{s:?}"
    );
    // Changed into something that is not an index: refused the same way.
    std::fs::write(&copy, b"not an index").unwrap();
    let s = open_and_wait(&root, &cache, &[ScipPhase::Refused]).expect("a status");
    assert!(s.reason.is_some(), "{s:?}");

    // Another repository's index: refused with the reason, nothing used.
    let other = scip::check_file(
        &fixture()
            .join("../python/index.scip")
            .canonicalize()
            .unwrap(),
    )
    .unwrap();
    scip::request(None, Some(other));
    let s = open_and_wait(&root, &cache, &[ScipPhase::Refused]).expect("a status");
    assert!(s.reason.as_deref().unwrap().contains("refused"), "{s:?}");

    // Forgotten: no status at all.
    scip::request(None, None);
    assert_eq!(open_and_wait(&root, &cache, &[]), None);
    assert_eq!(scip::remembered(&cache, &root), None);
}
