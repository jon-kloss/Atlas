//! A bounded wait for a bench page that never starts (#43).
//!
//! A bench page reports to the shell as soon as its script runs. When the page
//! cannot load (no `pnpm --dir ui dev` running, a missing build) nothing ever
//! reports, so the run would wait for its hour-long watchdog or forever. The
//! page marks first contact; a thread gives up when that has not happened by
//! the deadline.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long a bench page may take to make first contact with the shell.
pub const PAGE_CONTACT_DEADLINE: Duration = Duration::from_secs(30);

/// The text to show when the page never made contact.
#[must_use]
pub fn no_contact_message(what: &str) -> String {
    format!(
        "the {what} page did not start within {} s: could not load it; is `pnpm --dir ui dev` \
         running (dev build) or `ui/dist` built (release build)?",
        PAGE_CONTACT_DEADLINE.as_secs()
    )
}

/// Whether the page has made contact.
#[derive(Debug, Default)]
pub struct PageWatch {
    contacted: AtomicBool,
}

impl PageWatch {
    /// Called by the page's first command.
    pub fn contact(&self) {
        self.contacted.store(true, Ordering::Relaxed);
    }

    #[must_use]
    pub fn contacted(&self) -> bool {
        self.contacted.load(Ordering::Relaxed)
    }

    /// True when no contact was made and `elapsed` has reached `limit`.
    #[must_use]
    pub fn expired(&self, elapsed: Duration, limit: Duration) -> bool {
        !self.contacted() && elapsed >= limit
    }

    /// Waits on a thread; runs `on_expiry` once if the page has not made
    /// contact within `limit`, and returns quietly if it has.
    pub fn spawn(
        self: &Arc<Self>,
        limit: Duration,
        on_expiry: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<()> {
        let watch = Arc::clone(self);
        std::thread::Builder::new()
            .name("atlas-page-watch".into())
            .spawn(move || {
                let start = Instant::now();
                loop {
                    if watch.contacted() {
                        return;
                    }
                    if watch.expired(start.elapsed(), limit) {
                        on_expiry();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn expires_only_without_contact_and_after_the_limit() {
        let w = PageWatch::default();
        let limit = Duration::from_secs(30);
        assert!(!w.expired(Duration::from_secs(29), limit));
        assert!(w.expired(limit, limit));
        w.contact();
        assert!(!w.expired(Duration::from_secs(3600), limit));
    }

    #[test]
    fn gives_up_when_the_page_never_starts() {
        let w = Arc::new(PageWatch::default());
        let (tx, rx) = mpsc::channel();
        w.spawn(Duration::from_millis(100), move || {
            tx.send(()).unwrap();
        })
        .unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    #[test]
    fn stays_quiet_when_the_page_starts() {
        let w = Arc::new(PageWatch::default());
        let (tx, rx) = mpsc::channel();
        w.spawn(Duration::from_millis(300), move || {
            let _ = tx.send(());
        })
        .unwrap();
        w.contact();
        assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
    }

    #[test]
    fn message_names_the_cause() {
        let m = no_contact_message("web map");
        assert!(m.contains("pnpm --dir ui dev") && m.contains("web map"));
    }
}
