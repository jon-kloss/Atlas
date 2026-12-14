//! The repository thread feeds the search service (#424): names answer
//! once a real open reaches Ready, and nothing answers after it stops.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_api::search::SearchBackend;
use atlas_api::{ErrorCode, IndexPhase, LensId};
use atlas_app::repo::pipeline::ColdIndex;
use atlas_app::repo::search::shared;
use atlas_app::repo::{OpenRepo, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT, validate_root};

fn fixture(root: &Path) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/shapes.rs"),
        "pub struct Hexagon;\n\nimpl Hexagon {\n    pub fn corners(&self) -> u32 {\n        6\n    }\n}\n",
    )
    .unwrap();
    std::fs::write(root.join("src/main.py"), "def launch():\n    return 1\n").unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub mod shapes;\npub mod draw;\n").unwrap();
    std::fs::write(
        root.join("src/draw.rs"),
        "use crate::shapes::Hexagon;\n\npub fn draw(h: &Hexagon) -> u32 {\n    h.corners()\n}\n",
    )
    .unwrap();
}

#[test]
fn an_open_repository_is_searchable_and_a_stopped_one_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    fixture(&root);
    let options = RepoOptions {
        cache_root: tmp.path().join("cache"),
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live: Arc::new(atlas_app::repo::live::Watching {
            threads: 2,
            ..Default::default()
        }),
    };
    let mut repo = OpenRepo::open(validate_root(&root).unwrap(), options, Arc::new(|| {})).unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    let mut ready = false;
    while !ready {
        assert!(Instant::now() < end, "not ready");
        repo.drain(|u| {
            if let RepoUpdate::Index(s) = u {
                assert_ne!(s.phase, IndexPhase::Error, "{:?}", s.error);
                ready |= s.phase == IndexPhase::Ready;
            }
        });
        std::thread::sleep(Duration::from_millis(5));
    }
    let service = shared();
    // The name index is built on the search thread after Ready.
    let end = Instant::now() + Duration::from_secs(30);
    let answer = loop {
        service.settle();
        match service.search_names("Hexagon".into(), 10) {
            Ok(a) => break a,
            Err(e) => {
                assert_eq!(e.code, ErrorCode::NotFound, "{e}");
                assert!(Instant::now() < end, "search never became ready");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    assert_eq!(answer.hits[0].text, "Hexagon");
    assert_eq!(answer.hits[0].path.as_deref(), Some("src/shapes.rs"));
    // Once the live index has found and measured the connections, files
    // rank by reach: the shapes file is reached from the drawing file.
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        repo.drain(|_| {});
        service.settle();
        let a = service.search_names("Hexagon".into(), 10).unwrap();
        if a.hits[0].rank > 0.0 {
            break;
        }
        assert!(Instant::now() < end, "never ranked by reach: {a:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let topics = service.search_topic("launch".into(), 10).unwrap();
    assert!(
        topics.hits.iter().any(|h| h.path == "src/main.py"),
        "{topics:?}"
    );
    assert!(repo.session.shutdown(SHUTDOWN_LIMIT));
    assert_eq!(
        service.search_names("Hexagon".into(), 10).unwrap_err().code,
        ErrorCode::NoRepository
    );
}
