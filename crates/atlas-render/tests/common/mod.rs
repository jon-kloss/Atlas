//! Shared by every integration test file that opens a `Renderer`.
//!
//! The libtest harness runs the tests of one file on several threads. Each
//! GPU test creates, uses and drops its own wgpu device, so without this lock
//! several devices live at once. On software Vulkan (Mesa llvmpipe) that is
//! suspected to be behind rare SIGSEGVs in CI (issue #33). Holding one
//! process-wide lock for the whole test keeps a single device alive at a time.
//!
//! The lock is per test binary and needs plain `cargo test` (one process per
//! file, threads inside it), which is what CI uses. A runner that gives every
//! test its own process (nextest) bypasses it. Anything in the crate that
//! opens a device must live in `tests/` and take the lock.

use std::sync::{Mutex, MutexGuard};

static GPU: Mutex<()> = Mutex::new(());

/// Take this first thing in every test that opens a `Renderer`, and bind it
/// to a name (`let _gpu = common::gpu_lock();`, not `let _ = ...`) so it is
/// held until the end of the test. Locals drop in reverse order, so the
/// renderer is dropped while the lock is still held. A test that panicked
/// while holding it does not stop the others.
#[must_use = "bind the guard to a name so the lock is held for the whole test"]
pub fn gpu_lock() -> MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
