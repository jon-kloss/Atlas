//! One ordered event stream per webview (#121).
//!
//! A single hub thread owns the sequence counter and the subscribed
//! channels, so every subscriber sees events in `seq` order and a snapshot
//! is taken between two events, never in the middle of one. The hub keeps
//! the published snapshot (#124): it applies each event to it as it stamps
//! the `seq`, so a snapshot is exactly the state after its `seq`.
//! [`EventHub::publish`] only queues the event on an unbounded channel: it
//! never waits, so the main thread (render and input) may call it (SDD
//! 18.6, decision 0025).

use std::io;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread;

use atlas_api::{ApiError, ApiEvent, Envelope, ErrorCode, Snapshot};
use tauri::ipc::Channel;

/// Something an [`Envelope`] can be sent to: a Tauri channel in the app, a
/// recorder in tests.
pub trait Sink: Send + 'static {
    /// Whether `envelope` was handed on. `false` means the receiver is gone.
    fn send(&self, envelope: Envelope) -> bool;
}

impl Sink for Channel<Envelope> {
    fn send(&self, envelope: Envelope) -> bool {
        Channel::send(self, envelope).is_ok()
    }
}

enum Msg {
    Publish(ApiEvent),
    Subscribe(
        String,
        Box<dyn Sink>,
        SyncSender<Result<Snapshot, ApiError>>,
    ),
    Snapshot(SyncSender<Result<Snapshot, ApiError>>),
    Flush(SyncSender<()>),
}

/// Handle to the hub thread. Cheap to clone; the thread ends when the last
/// handle is dropped.
#[derive(Clone)]
pub struct EventHub {
    tx: Sender<Msg>,
}

impl EventHub {
    /// Starts the hub thread with `initial` as the published snapshot (its
    /// `seq` is ignored: the first event is 1).
    pub fn spawn(initial: Snapshot) -> io::Result<EventHub> {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("atlas-api-hub".into())
            .spawn(move || run(initial, rx))?;
        Ok(EventHub { tx })
    }

    /// Queues `event` for every subscriber. Never blocks. Events published
    /// from one thread keep their order.
    pub fn publish(&self, event: ApiEvent) {
        // A send fails only when the hub thread has gone, at shutdown.
        let _ = self.tx.send(Msg::Publish(event));
    }

    /// Registers `sink` as the stream of webview `key` (its label), sends
    /// it [`ApiEvent::Hello`], and returns the snapshot it starts from.
    /// Every event it receives afterwards has a higher `seq` than the
    /// snapshot. A webview has one stream: subscribing again (after a page
    /// reload) replaces its earlier sink. Fails when the hello cannot be
    /// sent, so the page knows to retry. Blocks until the hub thread
    /// answers: call it from a blocking context, not from the main thread.
    pub fn subscribe(&self, key: &str, sink: impl Sink) -> Result<Snapshot, ApiError> {
        let key = key.to_owned();
        self.ask(|reply| Msg::Subscribe(key, Box::new(sink), reply))
    }

    /// The current snapshot, stamped with the `seq` of the last event
    /// published before it. Blocks like [`EventHub::subscribe`].
    pub fn snapshot(&self) -> Result<Snapshot, ApiError> {
        self.ask(Msg::Snapshot)
    }

    /// Waits until every event published before this call was sent.
    pub fn flush(&self) {
        let (reply, rx) = mpsc::sync_channel(1);
        if self.tx.send(Msg::Flush(reply)).is_ok() {
            let _ = rx.recv();
        }
    }

    fn ask(
        &self,
        msg: impl FnOnce(SyncSender<Result<Snapshot, ApiError>>) -> Msg,
    ) -> Result<Snapshot, ApiError> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx.send(msg(reply)).map_err(|_| stopped())?;
        rx.recv().map_err(|_| stopped())?
    }
}

fn stopped() -> ApiError {
    ApiError::new(ErrorCode::Internal, "the event hub has stopped")
}

fn run(mut published: Snapshot, rx: Receiver<Msg>) {
    let mut seq: u32 = 0;
    published.seq = seq;
    let mut sinks: Vec<(String, Box<dyn Sink>)> = Vec::new();
    for msg in rx {
        match msg {
            Msg::Publish(event) => {
                seq = seq.wrapping_add(1);
                published.apply(&event);
                published.seq = seq;
                let envelope = Envelope { seq, event };
                // A webview that has gone (reload, layout change) fails here
                // once and is dropped: no log per frame.
                sinks.retain(|(_, s)| s.send(envelope.clone()));
            }
            Msg::Subscribe(key, sink, reply) => {
                // The webview's earlier stream (before a reload) ends here.
                sinks.retain(|(k, _)| *k != key);
                let snap = published.clone();
                seq = seq.wrapping_add(1);
                published.seq = seq;
                let hello = Envelope {
                    seq,
                    event: ApiEvent::Hello { seq: snap.seq },
                };
                let answer = if sink.send(hello) {
                    sinks.push((key, sink));
                    Ok(snap)
                } else {
                    Err(ApiError::new(
                        ErrorCode::Busy,
                        "the event channel closed during subscribe; subscribe again",
                    ))
                };
                let _ = reply.send(answer);
            }
            Msg::Snapshot(reply) => {
                let _ = reply.send(Ok(published.clone()));
            }
            Msg::Flush(reply) => {
                let _ = reply.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    type Log = Arc<Mutex<Vec<Envelope>>>;

    struct Recorder {
        log: Log,
        alive: Arc<AtomicBool>,
    }
    impl Sink for Recorder {
        fn send(&self, e: Envelope) -> bool {
            if !self.alive.load(Ordering::SeqCst) {
                return false;
            }
            self.log.lock().unwrap().push(e);
            true
        }
    }

    fn recorder() -> (Recorder, Log, Arc<AtomicBool>) {
        let log = Log::default();
        let alive = Arc::new(AtomicBool::new(true));
        (
            Recorder {
                log: log.clone(),
                alive: alive.clone(),
            },
            log,
            alive,
        )
    }

    fn hub() -> EventHub {
        EventHub::spawn(Snapshot::default()).unwrap()
    }

    fn hello(seq: u32, snap: u32) -> Envelope {
        Envelope {
            seq,
            event: ApiEvent::Hello { seq: snap },
        }
    }

    #[test]
    fn subscribers_see_events_in_order_after_their_snapshot() {
        let hub = hub();
        let (a, log_a, _) = recorder();
        let snap_a = hub.subscribe("a", a).unwrap();
        assert_eq!(snap_a.seq, 0);
        hub.publish(ApiEvent::Hello { seq: 100 });
        let (b, log_b, _) = recorder();
        let snap_b = hub.subscribe("b", b).unwrap();
        assert_eq!(snap_b.seq, 2);
        for n in 0..50 {
            hub.publish(ApiEvent::Hello { seq: n });
        }
        hub.flush();
        let a = log_a.lock().unwrap();
        let b = log_b.lock().unwrap();
        assert_eq!(a[0], hello(1, 0));
        assert_eq!(a[1], hello(2, 100));
        assert_eq!(b[0], hello(3, 2));
        // Both get the 50 later events, with the same seq, in order.
        assert_eq!(a.len(), 52);
        assert_eq!(b.len(), 51);
        assert_eq!(a[2..], b[1..]);
        assert!(a.windows(2).all(|w| w[0].seq < w[1].seq));
        assert!(b.iter().all(|e| e.seq > snap_b.seq));
        assert_eq!(hub.snapshot().unwrap().seq, 53);
    }

    #[test]
    fn a_dead_channel_is_removed() {
        let hub = hub();
        let (a, log_a, alive_a) = recorder();
        let (b, log_b, _) = recorder();
        hub.subscribe("a", a).unwrap();
        hub.subscribe("b", b).unwrap();
        alive_a.store(false, Ordering::SeqCst);
        hub.publish(ApiEvent::Hello { seq: 1 });
        // Revived, it still gets nothing: the failed send removed it.
        hub.flush();
        alive_a.store(true, Ordering::SeqCst);
        hub.publish(ApiEvent::Hello { seq: 2 });
        hub.flush();
        assert_eq!(log_a.lock().unwrap().len(), 1, "only its hello");
        assert_eq!(log_b.lock().unwrap().len(), 3);
    }

    #[test]
    fn a_sink_that_fails_its_hello_is_refused_and_not_kept() {
        let hub = hub();
        let (a, log_a, alive_a) = recorder();
        alive_a.store(false, Ordering::SeqCst);
        assert_eq!(hub.subscribe("a", a).unwrap_err().code, ErrorCode::Busy);
        alive_a.store(true, Ordering::SeqCst);
        hub.publish(ApiEvent::Hello { seq: 1 });
        hub.flush();
        assert!(log_a.lock().unwrap().is_empty());
    }

    #[test]
    fn the_snapshot_is_the_state_after_its_seq() {
        use atlas_api::{LensId, Theme};
        let hub = EventHub::spawn(Snapshot {
            seq: 99,
            theme: Theme::Blueprint,
            ..Snapshot::default()
        })
        .unwrap();
        let first = hub.snapshot().unwrap();
        assert_eq!(first.seq, 0);
        assert_eq!(first.theme, Theme::Blueprint);
        hub.publish(ApiEvent::LensChanged { lens: LensId::Size });
        let (a, log_a, _) = recorder();
        let snap = hub.subscribe("a", a).unwrap();
        assert_eq!(snap.seq, 1);
        assert_eq!(snap.lens, LensId::Size);
        hub.publish(ApiEvent::LensChanged {
            lens: LensId::Structure,
        });
        hub.flush();
        // The mirror: the snapshot plus every later event.
        let mut mirror = snap.clone();
        for e in log_a.lock().unwrap().iter().filter(|e| e.seq > snap.seq) {
            mirror.apply(&e.event);
            mirror.seq = e.seq;
        }
        assert_eq!(mirror, hub.snapshot().unwrap());
        assert_eq!(mirror.seq, 3);
    }

    #[test]
    fn every_snapshot_is_the_initial_state_plus_events_up_to_its_seq() {
        use atlas_api::{CameraSummary, LensId, Theme};
        let initial = Snapshot {
            theme: Theme::Blueprint,
            ..Snapshot::default()
        };
        let hub = EventHub::spawn(initial.clone()).unwrap();
        let (a, log, _) = recorder();
        hub.subscribe("a", a).unwrap();
        // Four publishers on their own threads while a fifth takes snapshots.
        let publishers: Vec<_> = (0..4u32)
            .map(|t| {
                let hub = hub.clone();
                thread::spawn(move || {
                    for n in 0..300u32 {
                        hub.publish(match n % 3 {
                            0 => ApiEvent::CameraChanged {
                                camera: CameraSummary {
                                    centre: [f64::from(t), f64::from(n)],
                                    ..CameraSummary::default()
                                },
                            },
                            1 => ApiEvent::LensChanged {
                                lens: if t % 2 == 0 {
                                    LensId::Size
                                } else {
                                    LensId::Structure
                                },
                            },
                            _ => ApiEvent::LowPowerChanged {
                                low_power: (n + t) % 2 == 0,
                            },
                        });
                    }
                })
            })
            .collect();
        let taker = {
            let hub = hub.clone();
            thread::spawn(move || {
                (0..200)
                    .map(|_| hub.snapshot().unwrap())
                    .collect::<Vec<_>>()
            })
        };
        for p in publishers {
            p.join().unwrap();
        }
        let mut snapshots = taker.join().unwrap();
        hub.flush();
        snapshots.push(hub.snapshot().unwrap());
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 1 + 4 * 300);
        for snap in &snapshots {
            let mut replay = initial.clone();
            for e in log.iter().filter(|e| e.seq <= snap.seq) {
                replay.apply(&e.event);
                replay.seq = e.seq;
            }
            assert_eq!(&replay, snap, "at seq {}", snap.seq);
        }
    }

    #[test]
    fn publish_from_many_threads_keeps_one_order() {
        let hub = hub();
        let (a, log_a, _) = recorder();
        let (b, log_b, _) = recorder();
        hub.subscribe("a", a).unwrap();
        hub.subscribe("b", b).unwrap();
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let hub = hub.clone();
                thread::spawn(move || {
                    for n in 0..200 {
                        hub.publish(ApiEvent::Hello { seq: t * 1000 + n });
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        hub.flush();
        let a = log_a.lock().unwrap();
        let b = log_b.lock().unwrap();
        assert_eq!(a.len(), 801);
        assert_eq!(a[1..], b[1..]);
        assert!(a[1..].windows(2).all(|w| w[1].seq == w[0].seq + 1));
        // Per publisher, its own order is kept.
        for t in 0..4u32 {
            let mine: Vec<u32> = a
                .iter()
                .filter_map(|e| match e.event {
                    ApiEvent::Hello { seq } if seq / 1000 == t && e.seq > 2 => Some(seq),
                    _ => None,
                })
                .collect();
            assert_eq!(mine, (0..200).map(|n| t * 1000 + n).collect::<Vec<_>>());
        }
    }

    #[test]
    fn subscribing_again_replaces_the_webviews_stream() {
        let hub = hub();
        let (old, log_old, _) = recorder();
        let (new, log_new, _) = recorder();
        hub.subscribe("main", old).unwrap();
        hub.subscribe("main", new).unwrap();
        hub.publish(ApiEvent::Hello { seq: 9 });
        hub.flush();
        assert_eq!(log_old.lock().unwrap().len(), 1, "only its hello");
        assert_eq!(log_new.lock().unwrap().len(), 2);
    }
}
