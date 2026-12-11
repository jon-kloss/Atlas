//! The renderer's input queue (SDD 18.6, decision 0006).
//!
//! Every transport pushes here. The end of the measured span is the moment an
//! event is stamped into the ready queue *on the main thread*:
//!
//! - a transport handler that already runs on the main thread (Tauri's sync
//!   commands, whichever IPC path delivered them) stamps and enqueues on
//!   arrival;
//! - a handler on another thread (the WebSocket reader) parks the event in a
//!   staging list and asks the event loop to call [`InputQueue::promote`],
//!   which stamps it when the main thread gets to it.
//!
//! Which case applied is recorded per event, not assumed. The render loop
//! drains the ready queue at the start of each frame. The locks are held for
//! a push or a swap only, so the main thread never waits on another thread
//! for longer than that.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, ThreadId};
use std::time::Instant;

use super::message::InputMessage;

/// How a message actually reached Rust.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Path {
    /// Tauri `invoke` through `fetch` to the `ipc:` protocol (raw body).
    Fetch,
    /// Tauri `invoke` through `window.ipc.postMessage` (JSON body).
    PostMessage,
    WebSocket,
}

impl Path {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fetch => "fetch",
            Self::PostMessage => "post-message",
            Self::WebSocket => "websocket",
        }
    }
}

/// Milliseconds since the shell started. One clock for event stamps and
/// for the page's clock samples.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    origin: Instant,
}

impl Clock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }

    #[must_use]
    pub fn now_ms(&self) -> f64 {
        self.origin.elapsed().as_secs_f64() * 1e3
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

/// An event in the ready queue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamped {
    pub msg: InputMessage,
    pub path: Path,
    /// [`Clock`] time it reached the ready queue on the main thread, ms.
    pub t_rust: f64,
    /// The transport handler ran on the main thread (enqueue on arrival).
    pub on_main_thread: bool,
    /// [`Clock`] time the transport's own thread received it, ms, for a
    /// message staged off the main thread; `None` when the handler that
    /// received it was already on the main thread (#50).
    pub t_arrive: Option<f64>,
}

/// What [`InputQueue::push`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Pushed {
    /// Stamped and ready.
    Ready,
    /// Parked: the caller must have the main thread call `promote`.
    Staged,
}

/// Most events the ready queue holds. Without a renderer nothing drains it;
/// beyond this the oldest are dropped, so memory stays bounded. Far above
/// any frame's worth (a 10,000-event burst fits many times over).
pub const MAX_READY: usize = 100_000;

pub struct InputQueue {
    main: ThreadId,
    clock: Clock,
    ready: Mutex<VecDeque<Stamped>>,
    staged: Mutex<Vec<(InputMessage, Path, f64)>>,
    /// Every stamped event, kept for `--bench input` only.
    log: Mutex<Option<Vec<Stamped>>>,
    /// Main-thread time of each input handler, ms (`--bench input`, #50).
    handler_log: Mutex<Option<Vec<f64>>>,
    /// [`Clock`] time of the last push, ms, as `f64` bits.
    last_push: AtomicU64,
}

impl InputQueue {
    /// A queue whose main thread is the calling thread.
    #[must_use]
    pub fn new(clock: Clock) -> Self {
        Self {
            main: thread::current().id(),
            clock,
            ready: Mutex::new(VecDeque::new()),
            staged: Mutex::new(Vec::new()),
            log: Mutex::new(None),
            handler_log: Mutex::new(None),
            last_push: AtomicU64::new(f64::NEG_INFINITY.to_bits()),
        }
    }

    #[must_use]
    pub fn clock(&self) -> Clock {
        self.clock
    }

    #[must_use]
    pub fn on_main_thread(&self) -> bool {
        thread::current().id() == self.main
    }

    /// Milliseconds since the last push from any thread; infinite before
    /// the first.
    #[must_use]
    pub fn since_last_push_ms(&self) -> f64 {
        self.clock.now_ms() - f64::from_bits(self.last_push.load(Ordering::Relaxed))
    }

    /// Accepts one message from a transport, from any thread.
    pub fn push(&self, msg: InputMessage, path: Path) -> Pushed {
        let now = self.clock.now_ms();
        self.last_push.store(now.to_bits(), Ordering::Relaxed);
        if self.on_main_thread() {
            self.stamp(std::iter::once((msg, path, None)));
            Pushed::Ready
        } else {
            lock(&self.staged).push((msg, path, now));
            Pushed::Staged
        }
    }

    /// Stamps every staged message into the ready queue. Does nothing off
    /// the main thread.
    pub fn promote(&self) {
        if !self.on_main_thread() {
            return;
        }
        let staged = std::mem::take(&mut *lock(&self.staged));
        if !staged.is_empty() {
            self.stamp(staged.into_iter().map(|(m, p, t)| (m, p, Some(t))));
        }
    }

    /// Stamps messages into the ready queue. `t_arrive` is `Some` for a
    /// message another thread received; `None` means this handler is on the
    /// main thread.
    fn stamp(&self, msgs: impl IntoIterator<Item = (InputMessage, Path, Option<f64>)>) {
        let t_rust = self.clock.now_ms();
        let mut ready = lock(&self.ready);
        let mut log = lock(&self.log);
        for (msg, path, t_arrive) in msgs {
            let s = Stamped {
                msg,
                path,
                t_rust,
                on_main_thread: t_arrive.is_none(),
                t_arrive,
            };
            if ready.len() >= MAX_READY {
                ready.pop_front();
            }
            ready.push_back(s);
            if let Some(log) = log.as_mut() {
                log.push(s);
            }
        }
    }

    /// Takes every ready event, oldest first. Main thread only; empty
    /// elsewhere.
    pub fn drain(&self, out: &mut Vec<Stamped>) {
        out.clear();
        if self.on_main_thread() {
            self.promote();
            out.extend(lock(&self.ready).drain(..));
        }
    }

    /// Starts keeping every stamped event (bench mode).
    pub fn start_log(&self) {
        *lock(&self.log) = Some(Vec::new());
        *lock(&self.handler_log) = Some(Vec::new());
    }

    /// Records how long one input handler took, ms, while logging (#50).
    pub fn note_handler(&self, ms: f64) {
        if let Some(v) = lock(&self.handler_log).as_mut()
            && v.len() < MAX_READY
        {
            v.push(ms);
        }
    }

    /// The handler times since the last take; logging continues.
    pub fn take_handler_log(&self) -> Vec<f64> {
        lock(&self.handler_log)
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The events logged since [`Self::start_log`] or the last take; logging
    /// continues.
    pub fn take_log(&self) -> Vec<Stamped> {
        lock(&self.log)
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }
}

/// A poisoned lock only means another thread panicked mid-push; the data is
/// a plain list and still usable.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::input::message::{Kind, sample};

    #[test]
    fn main_thread_push_is_ready_at_once() {
        let q = InputQueue::new(Clock::new());
        q.start_log();
        assert!(q.since_last_push_ms().is_infinite());
        assert_eq!(q.push(sample(Kind::KeyDown, 1), Path::Fetch), Pushed::Ready);
        assert!(q.since_last_push_ms() < 1_000.0);
        let mut out = Vec::new();
        q.drain(&mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].on_main_thread);
        assert_eq!(out[0].t_arrive, None);
        assert_eq!(out[0].path, Path::Fetch);
        assert!(out[0].t_rust >= 0.0);
        assert_eq!(q.take_log().len(), 1);
        assert!(q.take_log().is_empty());
        q.note_handler(0.25);
        assert_eq!(q.take_handler_log(), vec![0.25]);
        assert!(q.take_handler_log().is_empty());
    }

    #[test]
    fn other_threads_are_staged_until_the_main_thread_promotes() {
        let q = Arc::new(InputQueue::new(Clock::new()));
        let q2 = q.clone();
        thread::spawn(move || {
            assert_eq!(
                q2.push(sample(Kind::Wheel, 7), Path::WebSocket),
                Pushed::Staged
            );
            // Off the main thread these do nothing.
            q2.promote();
            let mut out = Vec::new();
            q2.drain(&mut out);
            assert!(out.is_empty());
        })
        .join()
        .unwrap();
        let mut out = Vec::new();
        q.drain(&mut out);
        assert_eq!(out.len(), 1);
        assert!(!out[0].on_main_thread);
        assert_eq!(out[0].msg.seq, 7);
        let arrived = out[0].t_arrive.expect("staged events keep their arrival");
        assert!(arrived <= out[0].t_rust);
    }

    #[test]
    fn undrained_queue_stays_bounded() {
        let q = InputQueue::new(Clock::new());
        for seq in 0..(MAX_READY as u32 + 10) {
            let _ = q.push(sample(Kind::PointerMove, seq), Path::Fetch);
        }
        let mut out = Vec::new();
        q.drain(&mut out);
        assert_eq!(out.len(), MAX_READY);
        assert_eq!(out[0].msg.seq, 10, "the oldest were dropped");
    }

    #[test]
    fn stamps_never_go_backwards() {
        let q = InputQueue::new(Clock::new());
        q.start_log();
        for seq in 0..1_000 {
            let _ = q.push(sample(Kind::PointerMove, seq), Path::PostMessage);
        }
        let log = q.take_log();
        assert!(log.windows(2).all(|w| w[0].t_rust <= w[1].t_rust));
    }
}
