//! Reading, saving and change detection against real files in a temporary
//! folder, with a fake node table and a fake change feed.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use atlas_api::{
    ApiEvent, DiskChange, Encoding, ErrorCode, LineEnding, ReadOnlyReason, SaveOutcome,
};
use atlas_core::NodeId;

use super::resolve::tests::FakePaths;
use super::*;

type Events = Arc<Mutex<Vec<DiskChange>>>;

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    paths: Arc<FakePaths>,
    files: Arc<Files>,
    events: Events,
}

fn repo(files: &[(u64, &str, &[u8])]) -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    for (_, rel, bytes) in files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    let ids: Vec<(u64, &str)> = files.iter().map(|(i, p, _)| (*i, *p)).collect();
    let paths = Arc::new(FakePaths::new(&root, &ids));
    let events = Events::default();
    let log = events.clone();
    let f = Files::new(
        paths.clone(),
        Box::new(move |e| {
            if let ApiEvent::FileChangedOnDisk { disk_change } = e {
                log.lock().unwrap().push(disk_change);
            }
        }),
    );
    Repo {
        _dir: dir,
        root,
        paths,
        files: Arc::new(f),
        events,
    }
}

fn id(n: u64) -> NodeId {
    NodeId(n)
}

/// Every file under `dir` with its bytes, and every folder.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let m = std::fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                stack.push(p.clone());
                out.insert(p, None);
            } else {
                out.insert(p.clone(), Some(std::fs::read(&p).unwrap_or_default()));
            }
        }
    }
    out
}

fn editor_text(r: &Repo, n: u64) -> (String, [u8; 32]) {
    let (_, read) = r.files.read(id(n)).unwrap();
    (read.text.unwrap(), read.facts.hash)
}

#[test]
fn reads_text_and_facts() {
    let r = repo(&[
        (1, "a.rs", b"\xEF\xBB\xBFfn a() {}\r\nfn b() {}\r\n"),
        (2, "img.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
        (3, "latin1.txt", b"caf\xE9\n"),
    ]);
    let (res, read) = r.files.read(id(1)).unwrap();
    let meta = file_meta(id(1), &res.entry.name, &read);
    assert_eq!(meta.name, "a.rs");
    assert_eq!(meta.encoding, Encoding::Utf8Bom);
    assert_eq!(meta.line_ending, LineEnding::CrLf);
    assert_eq!((meta.lines, meta.len), (2, 25.0));
    assert_eq!(meta.read_only, None);
    assert_eq!(read.text.as_deref(), Some("fn a() {}\nfn b() {}\n"));
    assert_eq!(meta.disk_hash.len(), 64);

    let (_, bin) = r.files.read(id(2)).unwrap();
    assert!(bin.facts.binary && bin.text.is_none());
    assert_eq!(bin.facts.read_only, Some(ReadOnlyReason::Binary));
    let frame = file_frame(id(2), "img.png", bin).unwrap();
    let f = atlas_api::frame::Frame::<atlas_api::frame::FileMeta>::decode(&frame).unwrap();
    assert!(f.payload.is_empty() && !f.meta.has_text && f.meta.binary);

    let (_, l1) = r.files.read(id(3)).unwrap();
    assert_eq!(l1.facts.read_only, Some(ReadOnlyReason::NotUtf8));
    assert_eq!(l1.text.as_deref(), Some("caf\u{FFFD}\n"));
}

#[test]
fn a_huge_file_is_described_without_its_text() {
    let r = repo(&[(1, "big.log", b"")]);
    let line = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\n";
    let mut f = std::fs::File::create(r.root.join("big.log")).unwrap();
    let n = (MAX_SEND_BYTES as usize) / line.len() + 1;
    for _ in 0..n {
        f.write_all(line.as_bytes()).unwrap();
    }
    drop(f);
    let (_, read) = r.files.read(id(1)).unwrap();
    assert!(read.text.is_none() && !read.facts.binary);
    assert_eq!(read.facts.read_only, Some(ReadOnlyReason::TooLarge));
    assert_eq!(read.facts.lines as usize, n);
    assert_eq!(read.facts.hash, hash_file(&r.root.join("big.log")).unwrap());
}

#[test]
fn save_writes_exactly_the_converted_bytes_and_nothing_else() {
    let files: &[(u64, &str, &[u8])] = &[
        (1, "src/crlf.rs", b"fn a() {}\r\nfn b() {}"),
        (2, "src/mixed.rs", b"a\r\nb\nc\r"),
        (3, "bom.txt", b"\xEF\xBB\xBFx\n"),
        (4, "cr.txt", b"one\rtwo\r"),
        (5, "src/other.rs", b"untouched\n"),
    ];
    let r = repo(files);
    std::fs::create_dir(r.root.join(".git")).unwrap();
    std::fs::write(r.root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let cases: &[(u64, &str, &[u8])] = &[
        (1, "fn a() {}\nfn c() {}\n", b"fn a() {}\r\nfn c() {}\r\n"),
        (2, "a\r\nb\nc\rd", b"a\r\nb\nc\rd"),
        (3, "x\ny", b"\xEF\xBB\xBFx\ny"),
        (4, "one\nthree\n", b"one\rthree\r"),
    ];
    for (n, edited, expect) in cases {
        let before = tree(&r.root);
        let (_, h) = editor_text(&r, *n);
        let out = r.files.save(id(*n), Some(h), edited).unwrap();
        let after = tree(&r.root);
        let changed: Vec<_> = after
            .iter()
            .filter(|(p, v)| before.get(*p) != Some(*v))
            .map(|(p, _)| p.clone())
            .collect();
        let target = r.root.join(files.iter().find(|f| f.0 == *n).unwrap().1);
        assert_eq!(
            changed,
            vec![target.clone()],
            "one changed file, no new ones"
        );
        assert_eq!(before.len(), after.len());
        assert_eq!(std::fs::read(&target).unwrap(), *expect);
        assert_eq!(
            out,
            SaveOutcome::Saved {
                disk_hash: hex(&hash(expect))
            }
        );
    }
}

#[test]
fn unedited_text_saves_back_to_the_same_bytes() {
    let files: &[(u64, &str, &[u8])] = &[
        (1, "a", b"a\r\nb\r\n"),
        (2, "b", b"a\r\nb\nc"),
        (3, "c", b"\xEF\xBB\xBF\r"),
        (4, "d", b""),
        (5, "e", "μ\n😀".as_bytes()),
    ];
    let r = repo(files);
    for (n, rel, bytes) in files {
        let (text, h) = editor_text(&r, *n);
        r.files.save(id(*n), Some(h), &text).unwrap();
        assert_eq!(std::fs::read(r.root.join(rel)).unwrap(), *bytes);
    }
}

#[test]
fn a_stale_hash_writes_nothing() {
    let r = repo(&[(1, "a.rs", b"one\n")]);
    let (_, h) = editor_text(&r, 1);
    std::fs::write(r.root.join("a.rs"), "two\n").unwrap();
    let out = r.files.save(id(1), Some(h), "mine\n").unwrap();
    assert_eq!(
        out,
        SaveOutcome::Conflict {
            disk_hash: Some(hex(&hash(b"two\n")))
        }
    );
    assert_eq!(std::fs::read(r.root.join("a.rs")).unwrap(), b"two\n");
    // No file: expecting none is a conflict too.
    let out = r.files.save(id(1), None, "mine\n").unwrap();
    assert!(matches!(out, SaveOutcome::Conflict { disk_hash: Some(_) }));
}

#[test]
fn read_only_files_are_refused() {
    let big = vec![b'a'; detect::MAX_EDIT_BYTES as usize + 1];
    let many = "x\n".repeat(detect::MAX_EDIT_LINES as usize + 1);
    let r = repo(&[
        (1, "big.txt", &big),
        (2, "many.txt", many.as_bytes()),
        (3, "bin.dat", b"\0\x01"),
        (4, "latin1.txt", b"caf\xE9"),
    ]);
    for (n, reason) in [
        (1, ReadOnlyReason::TooLarge),
        (2, ReadOnlyReason::TooManyLines),
        (3, ReadOnlyReason::Binary),
        (4, ReadOnlyReason::NotUtf8),
    ] {
        let (_, read) = r.files.read(id(n)).unwrap();
        assert_eq!(read.facts.read_only, Some(reason));
        let before = tree(&r.root);
        let out = r.files.save(id(n), Some(read.facts.hash), "x").unwrap();
        assert_eq!(out, SaveOutcome::Refused { reason });
        assert_eq!(tree(&r.root), before);
    }
}

#[cfg(unix)]
#[test]
fn permissions_links_and_read_only_files_survive_a_save() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let r = repo(&[
        (1, "run.sh", b"echo hi\n"),
        (2, "link.sh", b""),
        (3, "ro.txt", b"ro\n"),
    ]);
    let target = r.root.join("run.sh");
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o751)).unwrap();
    std::fs::hard_link(&target, r.root.join("hard.sh")).unwrap();
    std::fs::remove_file(r.root.join("link.sh")).unwrap();
    std::os::unix::fs::symlink("run.sh", r.root.join("link.sh")).unwrap();
    let ino = std::fs::metadata(&target).unwrap().ino();

    // Saved through the symbolic link: the link stays, its target changes.
    let (_, h) = editor_text(&r, 2);
    r.files.save(id(2), Some(h), "echo bye\n").unwrap();
    assert!(
        std::fs::symlink_metadata(r.root.join("link.sh"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let m = std::fs::metadata(&target).unwrap();
    assert_eq!(m.permissions().mode() & 0o777, 0o751);
    assert_eq!((m.ino(), m.nlink()), (ino, 2));
    assert_eq!(
        std::fs::read(r.root.join("hard.sh")).unwrap(),
        b"echo bye\n"
    );

    let ro = r.root.join("ro.txt");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o444)).unwrap();
    let (_, read) = r.files.read(id(3)).unwrap();
    assert_eq!(read.facts.read_only, Some(ReadOnlyReason::NotWritable));
    let out = r.files.save(id(3), Some(read.facts.hash), "rw\n").unwrap();
    assert_eq!(
        out,
        SaveOutcome::Refused {
            reason: ReadOnlyReason::NotWritable
        }
    );
    assert_eq!(std::fs::read(&ro).unwrap(), b"ro\n");
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_root_is_never_read_or_written() {
    let r = repo(&[(1, "out.txt", b"")]);
    let outside = r.root.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, "secret\n").unwrap();
    std::fs::remove_file(r.root.join("out.txt")).unwrap();
    std::os::unix::fs::symlink(&outside, r.root.join("out.txt")).unwrap();
    assert_eq!(r.files.read(id(1)).err().unwrap().code, ErrorCode::Refused);
    let err = r
        .files
        .save(id(1), Some(hash(b"secret\n")), "pwned\n")
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    assert_eq!(std::fs::read(&outside).unwrap(), b"secret\n");
}

#[test]
fn external_changes_publish_and_own_saves_do_not() {
    let r = repo(&[
        (1, "a.rs", b"one\n"),
        (2, "b.rs", b"b\n"),
        (3, "c.rs", b"c\n"),
    ]);
    r.files.open(id(1)).unwrap();
    r.files.open(id(2)).unwrap();
    // Our own save, then the watcher names the file: nothing.
    let (_, h) = editor_text(&r, 1);
    r.files.save(id(1), Some(h), "mine\n").unwrap();
    r.files.changed(&[id(1)], false);
    assert!(r.events.lock().unwrap().is_empty());
    // Someone else writes it.
    std::fs::write(r.root.join("a.rs"), "theirs\n").unwrap();
    r.files.changed(&[id(1), id(3)], false);
    // The same bytes again: no second event.
    r.files.changed(&[id(1)], false);
    // A file not open never publishes; `more` checks every open file.
    std::fs::write(r.root.join("c.rs"), "c2\n").unwrap();
    std::fs::write(r.root.join("b.rs"), "b2\n").unwrap();
    r.files.changed(&[], true);
    // Deleted: graph forgets it, file gone.
    std::fs::remove_file(r.root.join("b.rs")).unwrap();
    r.paths.files.lock().unwrap().remove(&2);
    r.files.changed(&[id(2)], false);
    let ev = r.events.lock().unwrap().clone();
    let n = |i: u64| Some(atlas_api::NodeId::from(id(i)));
    assert_eq!(
        ev,
        vec![
            DiskChange {
                generation: 1,
                node: n(1),
                disk_hash: Some(hex(&hash(b"theirs\n"))),
                deleted: false
            },
            DiskChange {
                generation: 2,
                node: n(2),
                disk_hash: Some(hex(&hash(b"b2\n"))),
                deleted: false
            },
            DiskChange {
                generation: 3,
                node: n(2),
                disk_hash: None,
                deleted: true
            },
        ]
    );
    // Closed files are not checked.
    r.files.close(id(1));
    std::fs::write(r.root.join("a.rs"), "again\n").unwrap();
    r.files.changed(&[id(1)], true);
    assert_eq!(r.events.lock().unwrap().len(), 3);
    assert_eq!(r.files.open_nodes(), vec![id(2)]);
}

#[test]
fn a_deleted_open_file_saves_again_only_when_expected() {
    let r = repo(&[(1, "src/a.rs", b"x\r\n")]);
    r.files.open(id(1)).unwrap();
    std::fs::remove_file(r.root.join("src/a.rs")).unwrap();
    r.paths.files.lock().unwrap().remove(&1);
    r.files.changed(&[id(1)], false);
    assert!(r.events.lock().unwrap()[0].deleted);
    // The editor still thinks the old file is there: conflict.
    let out = r.files.save(id(1), Some(hash(b"x\r\n")), "y\n").unwrap();
    assert_eq!(out, SaveOutcome::Conflict { disk_hash: None });
    // "Keep mine": saved again, with the file's old line endings.
    let out = r.files.save(id(1), None, "y\n").unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }));
    assert_eq!(std::fs::read(r.root.join("src/a.rs")).unwrap(), b"y\r\n");
    // Nothing published for our own write.
    r.files.changed(&[], true);
    assert_eq!(r.events.lock().unwrap().len(), 1);
    // Its folder gone: refused, nothing created.
    std::fs::remove_dir_all(r.root.join("src")).unwrap();
    r.files.changed(&[], true);
    let err = r.files.save(id(1), None, "z\n").unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    assert!(!r.root.join("src").exists());
}

#[test]
fn the_change_feed_hands_files_changed_to_its_thread() {
    use crate::api::Sink;
    let r = repo(&[(1, "a.rs", b"a\n")]);
    r.files.open(id(1)).unwrap();
    let feed = r.files.change_feed().unwrap();
    std::fs::write(r.root.join("a.rs"), "b\n").unwrap();
    assert!(feed.send(atlas_api::Envelope {
        seq: 1,
        event: ApiEvent::Hello { seq: 0 },
    }));
    assert!(feed.send(atlas_api::Envelope {
        seq: 2,
        event: ApiEvent::FilesChanged {
            changed_files: atlas_api::ChangedFiles {
                generation: 1,
                nodes: vec![id(1).into()],
                more: false,
            },
        },
    }));
    let start = std::time::Instant::now();
    while r.events.lock().unwrap().is_empty() {
        assert!(start.elapsed().as_secs() < 10, "no event");
        std::thread::yield_now();
    }
    assert_eq!(r.events.lock().unwrap()[0].node, Some(id(1).into()));
}

#[test]
fn expected_hash_header() {
    assert_eq!(parse_expected("").unwrap(), None);
    let h = hash(b"x");
    assert_eq!(parse_expected(&hex(&h)).unwrap(), Some(h));
    assert_eq!(parse_expected("zz").unwrap_err().code, ErrorCode::Refused);
}

#[cfg(unix)]
#[test]
fn saving_a_deleted_file_never_writes_outside_the_root() {
    let r = repo(&[(1, "src/a.rs", b"x\n")]);
    r.files.open(id(1)).unwrap();
    std::fs::remove_dir_all(r.root.join("src")).unwrap();
    r.paths.files.lock().unwrap().remove(&1);
    // The change feed only reports the deletion; it never writes.
    r.files.changed(&[id(1)], false);
    assert!(r.events.lock().unwrap()[0].deleted);
    assert!(!r.root.join("src").exists());
    // The folder comes back as a link to a folder outside the root.
    let outside = r.root.parent().unwrap().join("elsewhere");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, r.root.join("src")).unwrap();
    r.files.changed(&[], true);
    let err = r.files.save(id(1), None, "y\n").unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "nothing written outside"
    );
}

#[test]
fn a_recreated_file_saves_again_and_a_read_only_one_is_not_recreated() {
    let r = repo(&[(1, "a.rs", b"x\n"), (2, "latin1.txt", b"caf\xE9\n")]);
    r.files.open(id(1)).unwrap();
    r.files.open(id(2)).unwrap();
    for f in ["a.rs", "latin1.txt"] {
        std::fs::remove_file(r.root.join(f)).unwrap();
    }
    r.paths.files.lock().unwrap().clear();
    let SaveOutcome::Saved { disk_hash } = r.files.save(id(1), None, "y\n").unwrap() else {
        panic!("not saved");
    };
    // The graph has not caught up: the next save still works.
    let h = parse_expected(&disk_hash).unwrap();
    assert!(matches!(
        r.files.save(id(1), h, "z\n").unwrap(),
        SaveOutcome::Saved { .. }
    ));
    assert_eq!(std::fs::read(r.root.join("a.rs")).unwrap(), b"z\n");
    // Lossy text of a file that was not UTF-8 never replaces it.
    assert_eq!(
        r.files.save(id(2), None, "caf\u{FFFD}\n").unwrap(),
        SaveOutcome::Refused {
            reason: ReadOnlyReason::NotUtf8
        }
    );
    assert!(!r.root.join("latin1.txt").exists());
}
