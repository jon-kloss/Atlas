//! The first-launch drop target in the session (#137): whether an open is
//! taken, what a drag over the window shows, and what a drop does.

use std::path::PathBuf;

use atlas_api::{DropNotice, DropState, IndexPhase};

use super::{RepoRequest, Session};
use crate::drag_drop::{DropDecision, PathKind, decide_drop, path_kind};

impl Session {
    /// Whether a folder can be opened now: no repository is open, or the
    /// one open has no files (SDD 21), and no open is waiting.
    pub fn accepts_open(&self) -> bool {
        let s = self.state.snapshot();
        let empty = s.repo.is_some() && s.index.phase == IndexPhase::Ready && s.index.done == 0;
        (s.repo.is_none() || empty)
            && !self
                .repo_requests
                .iter()
                .any(|r| matches!(r, RepoRequest::Open { .. }))
    }

    /// A drag entered or left the window. Shown only where a drop would be
    /// taken.
    pub fn set_drop_hover(&mut self, over: bool) -> bool {
        let over = over && self.accepts_open();
        let mut drop = self.state.snapshot().drop.clone();
        if drop.hover == over {
            return false;
        }
        drop.hover = over;
        let event = self.state.set_drop(drop);
        self.publish(event)
    }

    /// Paths were dropped on the window. Taken only where a drop would be
    /// ([`Session::accepts_open`]); otherwise ignored.
    pub fn drop_paths(&mut self, paths: &[PathBuf]) -> bool {
        self.drop_paths_with(paths, path_kind)
    }

    pub(super) fn drop_paths_with(
        &mut self,
        paths: &[PathBuf],
        kind: impl Fn(&std::path::Path) -> PathKind,
    ) -> bool {
        let mut changed = self.set_drop_hover(false);
        if !self.accepts_open() {
            return changed;
        }
        let notice = match decide_drop(paths, kind) {
            DropDecision::Open(folder) => match crate::repo::validate_root(&folder) {
                Ok(root) => {
                    let label = folder.to_string_lossy().into_owned();
                    self.repo_requests.push(RepoRequest::Open { root, label });
                    return changed;
                }
                Err(_) => DropNotice::Unreadable,
            },
            DropDecision::Refuse(n) => n,
        };
        let mut drop: DropState = self.state.snapshot().drop.clone();
        drop.notice = Some(notice);
        drop.notice_count = drop.notice_count.wrapping_add(1);
        let event = self.state.set_drop(drop);
        changed |= self.publish(event);
        changed
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use atlas_api::{GitState, IndexState, RepoInfo};

    use super::*;
    use crate::api::spawn_hub;

    fn session() -> (Session, crate::api::EventHub) {
        let hub = spawn_hub().unwrap();
        let (s, _handle) = Session::new(hub.clone(), Arc::new(|| {}));
        (s, hub)
    }

    fn repo() -> RepoInfo {
        RepoInfo {
            name: "r".into(),
            branch: None,
            detached_at: None,
            root_label: "r".into(),
            levels: RepoInfo::all_levels(),
            git: GitState::None,
        }
    }

    fn ready(files: u32) -> IndexState {
        IndexState {
            phase: IndexPhase::Ready,
            done: files,
            ..IndexState::default()
        }
    }

    fn folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atlas-fl-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn a_drop_is_taken_with_no_repository_or_an_empty_one_only() {
        let (mut s, _hub) = session();
        assert!(s.accepts_open());
        s.set_repo(Some(repo()));
        s.set_index(IndexState {
            phase: IndexPhase::Indexing,
            ..IndexState::default()
        });
        assert!(!s.accepts_open(), "still indexing");
        s.set_index(ready(0));
        assert!(s.accepts_open(), "an empty repository takes a drop");
        s.set_index(ready(12));
        assert!(!s.accepts_open(), "a repository with files does not");
    }

    #[test]
    fn hover_follows_the_drag_and_shows_only_where_a_drop_is_taken() {
        let (mut s, hub) = session();
        assert!(s.set_drop_hover(true));
        assert!(!s.set_drop_hover(true), "no change, no event");
        hub.flush();
        assert!(hub.snapshot().unwrap().drop.hover);
        assert!(s.set_drop_hover(false));
        s.set_repo(Some(repo()));
        s.set_index(ready(3));
        assert!(!s.set_drop_hover(true), "a full repository shows nothing");
        hub.flush();
        assert!(!hub.snapshot().unwrap().drop.hover);
    }

    #[test]
    fn dropping_a_folder_queues_an_open_and_ends_the_hover() {
        let (mut s, hub) = session();
        let dir = folder("one");
        s.set_drop_hover(true);
        s.drop_paths(std::slice::from_ref(&dir));
        assert_eq!(
            s.take_repo_requests(),
            [RepoRequest::Open {
                root: dir.clone(),
                label: dir.to_string_lossy().into_owned()
            }]
        );
        hub.flush();
        let drop = hub.snapshot().unwrap().drop;
        assert!(!drop.hover);
        assert_eq!(drop.notice, None);
    }

    #[test]
    fn dropping_a_file_opens_its_folder() {
        let (mut s, _hub) = session();
        let dir = folder("file");
        let file = dir.join("a.txt");
        std::fs::write(&file, b"x").unwrap();
        s.drop_paths(&[file]);
        let [RepoRequest::Open { root, .. }] = &s.take_repo_requests()[..] else {
            panic!("one open expected");
        };
        assert_eq!(root, &dir);
    }

    #[test]
    fn dropping_two_things_opens_nothing_and_says_so_each_time() {
        let (mut s, hub) = session();
        let dir = folder("two");
        let two = [dir.clone(), dir];
        s.drop_paths(&two);
        s.drop_paths(&two);
        assert!(s.take_repo_requests().is_empty());
        hub.flush();
        let drop = hub.snapshot().unwrap().drop;
        assert_eq!(drop.notice, Some(DropNotice::Several));
        assert_eq!(drop.notice_count, 2, "the same notice twice is two values");
    }

    #[test]
    fn a_missing_path_is_refused_with_a_notice() {
        let (mut s, hub) = session();
        s.drop_paths(&[PathBuf::from("/definitely/not/here")]);
        assert!(s.take_repo_requests().is_empty());
        hub.flush();
        assert_eq!(
            hub.snapshot().unwrap().drop.notice,
            Some(DropNotice::NotAFolder)
        );
    }

    #[test]
    fn a_folder_that_cannot_be_opened_gives_the_unreadable_notice() {
        let (mut s, hub) = session();
        let dir = folder("gone");
        s.drop_paths_with(&[dir.join("never")], |_| PathKind::Folder);
        assert!(s.take_repo_requests().is_empty());
        hub.flush();
        assert_eq!(
            hub.snapshot().unwrap().drop.notice,
            Some(DropNotice::Unreadable)
        );
    }

    #[test]
    fn a_drop_on_a_repository_with_files_is_ignored() {
        let (mut s, hub) = session();
        s.set_repo(Some(repo()));
        s.set_index(ready(5));
        s.drop_paths(&[folder("busy")]);
        s.drop_paths(&[folder("busy"), folder("busy")]);
        assert!(s.take_repo_requests().is_empty());
        hub.flush();
        let drop = hub.snapshot().unwrap().drop;
        assert_eq!(
            (drop.notice, drop.notice_count),
            (None, 0),
            "no notice either"
        );
    }

    #[test]
    fn a_drop_on_an_empty_repository_opens_the_new_folder() {
        let (mut s, _hub) = session();
        s.set_repo(Some(repo()));
        s.set_index(ready(0));
        let dir = folder("empty");
        s.drop_paths(std::slice::from_ref(&dir));
        // A second drop before the shell took the first changes nothing.
        s.drop_paths(&[dir]);
        assert_eq!(s.take_repo_requests().len(), 1);
    }
}
