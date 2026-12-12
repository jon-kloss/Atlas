//! One process-wide lock for the unit tests that open a wgpu device (#262).
//!
//! The libtest harness runs the tests of this crate on several threads, so
//! without this lock several devices live at once. The app only ever has one.
//! On software Vulkan (Mesa lavapipe on the Ubuntu CI runner) concurrent
//! devices are behind rare SIGSEGVs, as they were in `atlas-render` (#33,
//! which `atlas-render/tests/common` fixed the same way).
//!
//! The lock is per test binary and needs plain `cargo test` (one process per
//! crate, threads inside it), which is what CI uses. Every unit test under
//! `src/` that opens a `Renderer`, directly or through a suite, takes it
//! first. It does not reach the integration tests in `tests/`, which run the
//! `atlas-bench` binary as a child process (one GPU test there today).

use std::sync::{Mutex, MutexGuard};

static GPU: Mutex<()> = Mutex::new(());

/// Take this first thing in every test that opens a `Renderer`, and bind it
/// to a name (`let _gpu = gpu_lock();`, not `let _ = ...`) so it is held
/// until the end of the test. Locals drop in reverse order, so whatever the
/// test opened is dropped while the lock is still held. A test that panicked
/// while holding it does not stop the others.
#[must_use = "bind the guard to a name so the lock is held for the whole test"]
pub(crate) fn gpu_lock() -> MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::gpu_lock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::Duration;

    /// Threads that start together still hold the lock one at a time, and a
    /// panic while holding it does not wedge the others.
    #[test]
    fn holders_never_overlap_and_a_panic_does_not_wedge_it() {
        let _ = thread::spawn(|| {
            let _gpu = gpu_lock();
            panic!("poison the lock on purpose");
        })
        .join();

        let threads = 8;
        let live = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(Barrier::new(threads));
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let (live, most, start) = (live.clone(), most.clone(), start.clone());
                thread::spawn(move || {
                    start.wait();
                    let _gpu = gpu_lock();
                    let now = live.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(5));
                    live.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(most.load(Ordering::SeqCst), 1);
    }

    /// Every unit test in this crate that opens a renderer takes the lock:
    /// a test body that calls one of the openers binds `gpu_lock()` before it.
    #[test]
    fn every_test_that_opens_a_renderer_takes_the_lock() {
        const OPENERS: [&str; 4] = [
            "run_offscreen(",
            "run_window(",
            "Renderer::new",
            "Frame.run(",
        ];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src];
        let mut missing = Vec::new();
        let mut checked = 0;
        while let Some(path) = files.pop() {
            if path.is_dir() {
                files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") || path.ends_with("gpu_lock.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // Each piece after a `#[test]` runs to the next one: a test body
            // plus, at worst, non-test code after it, which errs strict.
            for body in text.split("#[test]").skip(1) {
                let first_opener = OPENERS.iter().filter_map(|o| body.find(o)).min();
                if let Some(at) = first_opener {
                    checked += 1;
                    // The lock is taken before the first opener.
                    if !body[..at].contains("let _gpu = gpu_lock();") {
                        let name = body.split("fn ").nth(1).and_then(|r| r.split('(').next());
                        missing.push(format!("{}: {}", path.display(), name.unwrap_or("?")));
                    }
                }
            }
        }
        assert!(
            checked >= 2,
            "the frame tests open renderers; found {checked}"
        );
        assert!(
            missing.is_empty(),
            "tests open a renderer without gpu_lock(): {missing:?}"
        );
    }
}
