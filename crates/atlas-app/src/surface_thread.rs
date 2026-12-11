//! The swap-chain thread (#50; the default since decision 0025, `--no-surface-thread` turns it off).
//!
//! With vsync, getting the next surface texture waits for the display
//! (CAMetalLayer `nextDrawable` on Metal, the frame-latency waitable on
//! DX12) and some backends wait in present. On the main thread that wait
//! delays every forwarded input event, because the webview delivers them to
//! the main thread. Here a small thread does only the two swap-chain calls:
//! it acquires a texture and hands it to the main thread, which selects,
//! encodes and submits as before, then hands the texture back to present.
//!
//! Rules:
//!
//! - The main thread never waits on this thread while the window is open. It
//!   looks for finished jobs with `try_recv`; the thread wakes the event
//!   loop when one is done. The only wait is bounded and at shutdown
//!   ([`SurfaceThread::shutdown`]), so the surface is not dropped under a
//!   blocked acquire.
//! - At most one texture exists (wgpu allows one acquired texture per
//!   surface), so the main thread resizes or reconfigures only when the
//!   [`Pipeline`] is idle; a resize that arrives earlier waits for that.
//! - Rendering, the camera and every window and webview call stay on the
//!   main thread.

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use atlas_render::{AcquiredSurface, PresentFrame, SurfaceLink};

/// Where the swap-chain thread is in its work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// No job: no texture exists. Resizing is safe.
    Idle,
    /// Waiting for the next texture.
    Acquiring,
    /// Presenting; then idle.
    Presenting,
    /// Presenting, then acquiring the next texture.
    PresentingThenAcquiring,
}

/// What the main thread does with a texture that just arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnAcquired {
    /// Draw into it and send it back to present.
    Draw,
    /// Drop it and apply this resize first (the pipeline is idle again).
    DiscardAndResize((u32, u32)),
}

/// The main thread's bookkeeping of the swap-chain thread. Pure, so the
/// ordering rules are tested without a GPU.
#[derive(Clone, Debug)]
pub struct Pipeline {
    stage: Stage,
    resize: Option<(u32, u32)>,
    /// No new acquire before this time (ms on any steady clock): after a
    /// skipped acquire (hidden window, time-out) the thread would otherwise
    /// spin.
    backoff_until: f64,
}

/// Wait after a skipped acquire before asking again, ms.
pub const SKIP_BACKOFF_MS: f64 = 8.0;

impl Default for Pipeline {
    fn default() -> Self {
        Self {
            stage: Stage::Idle,
            resize: None,
            backoff_until: f64::NEG_INFINITY,
        }
    }
}

impl Pipeline {
    #[cfg(test)]
    fn stage(&self) -> Stage {
        self.stage
    }

    #[must_use]
    pub fn idle(&self) -> bool {
        self.stage == Stage::Idle
    }

    /// A resize waiting for the texture to come back, if any.
    #[must_use]
    pub fn pending_resize(&self) -> Option<(u32, u32)> {
        self.resize
    }

    /// The window changed size. `Some` when it can be applied now; otherwise
    /// it is kept (the newest wins) until the pipeline is idle.
    pub fn request_resize(&mut self, size: (u32, u32)) -> Option<(u32, u32)> {
        if self.idle() {
            self.resize = None;
            Some(size)
        } else {
            self.resize = Some(size);
            None
        }
    }

    /// Whether to send an acquire now: idle, nothing waiting to resize, not
    /// backing off, and a frame is wanted.
    #[must_use]
    pub fn may_acquire(&self, now_ms: f64, want: bool) -> bool {
        want && self.idle() && self.resize.is_none() && now_ms >= self.backoff_until
    }

    pub fn sent_acquire(&mut self) {
        debug_assert!(self.idle());
        self.stage = Stage::Acquiring;
    }

    /// A texture arrived (or the reason there is none, which the renderer
    /// turns into a skipped frame).
    pub fn acquired(&mut self) -> OnAcquired {
        debug_assert_eq!(self.stage, Stage::Acquiring);
        match self.resize.take() {
            Some(size) => {
                self.stage = Stage::Idle;
                OnAcquired::DiscardAndResize(size)
            }
            None => OnAcquired::Draw,
        }
    }

    /// The main thread drew and sent the frame back to present.
    pub fn sent_present(&mut self, acquire_next: bool) {
        self.stage = if acquire_next {
            Stage::PresentingThenAcquiring
        } else {
            Stage::Presenting
        };
    }

    /// The frame was skipped: no texture to present. Backs off when the
    /// acquire itself gave nothing (hidden window, time-out).
    pub fn skipped(&mut self, now_ms: f64, back_off: bool) -> Option<(u32, u32)> {
        self.stage = Stage::Idle;
        if back_off {
            self.backoff_until = now_ms + SKIP_BACKOFF_MS;
        }
        self.resize.take()
    }

    /// The thread presented. `Some` is a resize to apply now (idle again).
    pub fn presented(&mut self) -> Option<(u32, u32)> {
        match self.stage {
            Stage::PresentingThenAcquiring => {
                self.stage = Stage::Acquiring;
                None
            }
            _ => {
                self.stage = Stage::Idle;
                self.resize.take()
            }
        }
    }
}

/// The two swap-chain calls, so the thread is tested with a fake.
pub trait Link: Send + 'static {
    type Acquired: Send + 'static;
    type Frame: Send + 'static;
    fn acquire(&self) -> Self::Acquired;
    /// Presents; returns whether the owner must reconfigure now.
    fn present(&self, frame: Self::Frame) -> bool;
}

impl Link for SurfaceLink {
    type Acquired = AcquiredSurface;
    type Frame = PresentFrame;
    fn acquire(&self) -> AcquiredSurface {
        SurfaceLink::acquire(self)
    }
    fn present(&self, frame: PresentFrame) -> bool {
        SurfaceLink::present(self, frame)
    }
}

/// A job for the thread. Each carries a fresh link: a recreated surface
/// replaces the old one.
pub enum Job<L: Link> {
    Acquire(L),
    Present {
        link: L,
        frame: L::Frame,
        acquire_next: bool,
    },
}

/// A finished job.
pub enum Done<L: Link> {
    Acquired {
        acquired: L::Acquired,
        /// Time the thread spent getting it, ms.
        wait_ms: f64,
    },
    Presented {
        reconfigure: bool,
    },
}

/// The swap-chain thread ended while the window was open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone;

/// The running thread, owned by the main thread.
pub struct SurfaceThread<L: Link> {
    jobs: Option<mpsc::Sender<Job<L>>>,
    done: mpsc::Receiver<Done<L>>,
    finished: mpsc::Receiver<()>,
}

impl<L: Link> SurfaceThread<L> {
    /// Starts the thread. `wake` runs on it after each finished job and must
    /// make the main thread look for results (wake the event loop).
    pub fn spawn(wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (jobs_tx, jobs_rx) = mpsc::channel::<Job<L>>();
        let (done_tx, done_rx) = mpsc::channel::<Done<L>>();
        let (fin_tx, fin_rx) = mpsc::channel::<()>();
        thread::Builder::new()
            .name("atlas-surface".into())
            .spawn(move || {
                let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
                let acquire = |link: &L| {
                    let t = Instant::now();
                    let acquired = link.acquire();
                    Done::Acquired {
                        acquired,
                        wait_ms: ms(t),
                    }
                };
                while let Ok(job) = jobs_rx.recv() {
                    let mut out = Vec::with_capacity(2);
                    match job {
                        Job::Acquire(link) => out.push(acquire(&link)),
                        Job::Present {
                            link,
                            frame,
                            acquire_next,
                        } => {
                            let reconfigure = link.present(frame);
                            // Tell the main thread at once, then wait for the
                            // next texture.
                            let _ = done_tx.send(Done::Presented { reconfigure });
                            wake();
                            if acquire_next {
                                out.push(acquire(&link));
                            }
                        }
                    }
                    for d in out {
                        if done_tx.send(d).is_err() {
                            break;
                        }
                        wake();
                    }
                }
                let _ = fin_tx.send(());
            })?;
        Ok(Self {
            jobs: Some(jobs_tx),
            done: done_rx,
            finished: fin_rx,
        })
    }

    /// Queues a job. `false` when the thread has gone.
    pub fn send(&self, job: Job<L>) -> bool {
        self.jobs.as_ref().is_some_and(|j| j.send(job).is_ok())
    }

    /// The next finished job, without waiting. `Err` when the thread has
    /// gone (it panicked): no result will ever come.
    pub fn try_done(&self) -> Result<Option<Done<L>>, Gone> {
        match self.done.try_recv() {
            Ok(d) => Ok(Some(d)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(Gone),
        }
    }

    /// Stops the thread: no new job, then waits at most `limit` for the job
    /// in hand to finish, so the caller can drop the surface's owner after
    /// it. Finished jobs (and any texture in them) are dropped. Returns
    /// whether the thread finished in time.
    pub fn shutdown(&mut self, limit: Duration) -> bool {
        self.jobs = None;
        let ok = self.finished.recv_timeout(limit).is_ok();
        while self.done.try_recv().is_ok() {}
        ok
    }
}

impl<L: Link> Drop for SurfaceThread<L> {
    fn drop(&mut self) {
        // Ends the thread's loop after its current job; never waits.
        self.jobs = None;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn a_resize_waits_for_the_texture_to_come_back() {
        let mut p = Pipeline::default();
        assert_eq!(p.request_resize((10, 10)), Some((10, 10)), "idle: at once");
        assert!(p.may_acquire(0.0, true));
        assert!(!p.may_acquire(0.0, false), "only when a frame is wanted");
        p.sent_acquire();
        assert!(!p.may_acquire(0.0, true), "one texture at a time");
        // Resized while the thread waits for a texture: kept, newest wins.
        assert_eq!(p.request_resize((20, 20)), None);
        assert_eq!(p.request_resize((30, 30)), None);
        assert_eq!(p.pending_resize(), Some((30, 30)));
        assert_eq!(p.acquired(), OnAcquired::DiscardAndResize((30, 30)));
        assert!(p.idle());
        assert_eq!(p.pending_resize(), None);
        assert!(p.may_acquire(0.0, true));
    }

    #[test]
    fn present_then_acquire_keeps_the_pipeline_busy() {
        let mut p = Pipeline::default();
        p.sent_acquire();
        assert_eq!(p.acquired(), OnAcquired::Draw);
        p.sent_present(true);
        assert_eq!(p.stage(), Stage::PresentingThenAcquiring);
        // A resize now waits through the next acquire.
        assert_eq!(p.request_resize((5, 6)), None);
        assert_eq!(p.presented(), None);
        assert_eq!(p.stage(), Stage::Acquiring);
        assert_eq!(p.acquired(), OnAcquired::DiscardAndResize((5, 6)));
        assert!(p.idle());
    }

    #[test]
    fn present_without_acquire_goes_idle_and_releases_a_resize() {
        let mut p = Pipeline::default();
        p.sent_acquire();
        assert_eq!(p.acquired(), OnAcquired::Draw);
        p.sent_present(false);
        assert_eq!(p.request_resize((7, 8)), None);
        assert_eq!(p.presented(), Some((7, 8)));
        assert!(p.idle());
    }

    #[test]
    fn a_skipped_acquire_backs_off() {
        let mut p = Pipeline::default();
        p.sent_acquire();
        assert_eq!(p.acquired(), OnAcquired::Draw);
        assert_eq!(p.skipped(100.0, true), None);
        assert!(p.idle());
        assert!(!p.may_acquire(100.0, true), "a hidden window must not spin");
        assert!(p.may_acquire(100.0 + SKIP_BACKOFF_MS, true));
        // A frame skipped for another reason (resized to zero) does not.
        p.sent_acquire();
        let _ = p.acquired();
        assert_eq!(p.skipped(200.0, false), None);
        assert!(p.may_acquire(200.0, true));
    }

    /// A fake swap chain: acquire takes `delay`, frames are numbers, and the
    /// log records the order of calls.
    #[derive(Clone)]
    struct Fake {
        delay: Duration,
        log: Arc<Mutex<Vec<String>>>,
        next: Arc<AtomicUsize>,
    }

    impl Link for Fake {
        type Acquired = usize;
        type Frame = usize;
        fn acquire(&self) -> usize {
            thread::sleep(self.delay);
            let n = self.next.fetch_add(1, Ordering::SeqCst);
            self.log.lock().unwrap().push(format!("acquire {n}"));
            n
        }
        fn present(&self, frame: usize) -> bool {
            self.log.lock().unwrap().push(format!("present {frame}"));
            frame == 1
        }
    }

    fn fake(delay_ms: u64) -> Fake {
        Fake {
            delay: Duration::from_millis(delay_ms),
            log: Arc::default(),
            next: Arc::default(),
        }
    }

    fn wait_done<L: Link>(t: &SurfaceThread<L>) -> Done<L> {
        let start = Instant::now();
        loop {
            if let Some(d) = t.try_done().unwrap() {
                return d;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "no result");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn the_thread_acquires_presents_and_wakes_in_order() {
        let link = fake(5);
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let t = SurfaceThread::<Fake>::spawn(move || {
            w.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        // The main thread's call returns at once, however slow the acquire.
        let sent = Instant::now();
        assert!(t.send(Job::Acquire(link.clone())));
        assert!(sent.elapsed() < Duration::from_millis(5));
        assert!(t.try_done().unwrap().is_none(), "nothing yet: no waiting");
        let Done::Acquired { acquired, wait_ms } = wait_done(&t) else {
            panic!("expected a texture");
        };
        assert_eq!(acquired, 0);
        assert!(wait_ms >= 4.0, "{wait_ms}");
        assert!(t.send(Job::Present {
            link: link.clone(),
            frame: acquired,
            acquire_next: true,
        }));
        let Done::Presented { reconfigure, .. } = wait_done(&t) else {
            panic!("expected presented");
        };
        assert!(!reconfigure);
        let Done::Acquired { acquired, .. } = wait_done(&t) else {
            panic!("expected the next texture");
        };
        assert_eq!(acquired, 1);
        assert!(t.send(Job::Present {
            link: link.clone(),
            frame: acquired,
            acquire_next: false,
        }));
        let Done::Presented { reconfigure, .. } = wait_done(&t) else {
            panic!("expected presented");
        };
        assert!(reconfigure, "the link's answer is passed back");
        assert_eq!(
            *link.log.lock().unwrap(),
            ["acquire 0", "present 0", "acquire 1", "present 1"]
        );
        assert_eq!(wakes.load(Ordering::SeqCst), 4, "one wake per result");
    }

    #[test]
    fn shutdown_waits_for_the_job_in_hand_and_no_longer() {
        let link = fake(30);
        let mut t = SurfaceThread::<Fake>::spawn(|| {}).unwrap();
        assert!(t.send(Job::Acquire(link.clone())));
        thread::sleep(Duration::from_millis(5));
        // The acquire in hand finishes before shutdown returns.
        assert!(t.shutdown(Duration::from_secs(5)));
        assert_eq!(*link.log.lock().unwrap(), ["acquire 0"]);
        assert!(!t.send(Job::Acquire(link.clone())), "no job after shutdown");

        // A job that never finishes in time: shutdown gives up at the limit.
        let slow = fake(2_000);
        let mut t = SurfaceThread::<Fake>::spawn(|| {}).unwrap();
        assert!(t.send(Job::Acquire(slow)));
        thread::sleep(Duration::from_millis(5));
        let start = Instant::now();
        assert!(!t.shutdown(Duration::from_millis(50)));
        assert!(start.elapsed() < Duration::from_millis(1_000));
    }

    /// A thread that panics is seen as gone, so the main thread can fall
    /// back instead of waiting for a texture forever.
    #[test]
    fn a_dead_thread_is_reported_gone() {
        struct Panics;
        impl Link for Panics {
            type Acquired = ();
            type Frame = ();
            fn acquire(&self) {
                panic!("acquire failed (test)");
            }
            fn present(&self, (): ()) -> bool {
                false
            }
        }
        let t = SurfaceThread::<Panics>::spawn(|| {}).unwrap();
        assert!(t.send(Job::Acquire(Panics)));
        let start = Instant::now();
        loop {
            match t.try_done() {
                Err(Gone) => break,
                Ok(Some(_)) => panic!("no result expected"),
                Ok(None) => {}
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "never reported gone"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn dropping_the_handle_never_waits() {
        let t = SurfaceThread::<Fake>::spawn(|| {}).unwrap();
        assert!(t.send(Job::Acquire(fake(1_000))));
        let start = Instant::now();
        drop(t);
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    /// The real link's types can cross threads (compile-time check).
    #[test]
    fn real_link_types_are_send() {
        fn send<T: Send>() {}
        send::<SurfaceLink>();
        send::<AcquiredSurface>();
        send::<PresentFrame>();
    }
}
