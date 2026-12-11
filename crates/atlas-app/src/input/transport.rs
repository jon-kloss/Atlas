//! Input transports: ways for the page's records to reach the queue. One
//! trait here, one TypeScript interface in `ui/src/input/transport.ts`; the
//! shell picks one at start-up (`--transport`), and `--bench input` runs each
//! in turn.
//!
//! | Transport | Page side | Rust side | Handler thread |
//! | --- | --- | --- | --- |
//! | `invoke` | Tauri `invoke`, a `fetch` to the `ipc:` protocol | the sync command `input_event` | main (WebKit and WebView2 call protocol handlers there) |
//! | `post-message` | the same `invoke`, after Tauri falls back to `window.ipc.postMessage` | the same command | main |
//! | `websocket` | a `WebSocket` to `127.0.0.1` | a reader thread per connection | its own; the main thread stamps on pick-up |
//!
//! Tauri 2.13 has no public handler for raw `postMessage`: Tauri installs
//! wry's IPC handler itself and drops any message without the page's private
//! invoke key. Its own postMessage path is reachable only as the fallback
//! inside `invoke`, which the page triggers by failing one `ipc:` fetch.
//!
//! The thread is checked for every event ([`super::queue::Stamped`]), not
//! taken from this table.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use serde_json::json;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::http::StatusCode;
use tungstenite::{Message, WebSocket};

use super::message::{InputMessage, TransportId};
use super::queue::{InputQueue, Path, Pushed};

/// What every transport tells the shell and the page.
pub trait Transport: Send + Sync {
    fn id(&self) -> TransportId;

    /// A source the page's content security policy must add to
    /// `connect-src` for this transport, beyond what `tauri.conf.json`
    /// allows. Added at run time only when the transport is in use.
    fn connect_src(&self) -> Option<String> {
        None
    }

    /// What the page needs to use it, sent with the `input_config` reply.
    fn page_config(&self) -> serde_json::Value {
        json!({ "transport": self.id().as_str() })
    }
}

/// `invoke` and `post-message`: both arrive through Tauri's IPC and the
/// `input_event` command; only the page's path differs.
pub struct IpcTransport(pub TransportId);

impl Transport for IpcTransport {
    fn id(&self) -> TransportId {
        self.0
    }
}

/// The opt-in WebSocket transport: a listener on `127.0.0.1` at a port the
/// system picks, accepting only connections that present the per-launch
/// token. It is never the default (SDD 20: it opens a local listener).
pub struct WebSocketTransport {
    port: u16,
    token: String,
}

/// Bytes of randomness in a token.
const TOKEN_BYTES: usize = 32;

impl WebSocketTransport {
    /// Binds the listener. Call [`WebSocketTransport::serve`] once the event
    /// loop exists.
    pub fn bind() -> io::Result<(Self, TcpListener)> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        let port = listener.local_addr()?.port();
        let mut bytes = [0u8; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let token = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok((Self { port, token }, listener))
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Accepts connections on a background thread. Each accepted record is
    /// pushed into `queue`; `wake` must make the main thread call
    /// [`InputQueue::promote`]. Each record is acknowledged with its
    /// sequence number (4 bytes, little-endian) so the page can time the
    /// round trip.
    pub fn serve<W>(&self, listener: TcpListener, queue: Arc<InputQueue>, wake: W) -> io::Result<()>
    where
        W: Fn() + Send + Sync + 'static,
    {
        let token = self.token.clone();
        let wake = Arc::new(wake);
        thread::Builder::new()
            .name("atlas-input-ws".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let (token, queue, wake) = (token.clone(), queue.clone(), wake.clone());
                    let _ = thread::Builder::new()
                        .name("atlas-input-ws-conn".into())
                        .spawn(move || connection(stream, &token, &queue, &*wake));
                }
            })?;
        Ok(())
    }
}

impl Transport for WebSocketTransport {
    fn id(&self) -> TransportId {
        TransportId::WebSocket
    }

    fn connect_src(&self) -> Option<String> {
        Some(format!("ws://127.0.0.1:{}", self.port))
    }

    fn page_config(&self) -> serde_json::Value {
        json!({
            "transport": self.id().as_str(),
            "url": format!("ws://127.0.0.1:{}/?token={}", self.port, self.token),
        })
    }
}

/// Whether a handshake request carries `token` as its `token` query value.
/// Compared without an early exit, so timing does not reveal a prefix.
#[must_use]
pub fn token_matches(query: Option<&str>, token: &str) -> bool {
    let presented = query
        .unwrap_or("")
        .split('&')
        .find_map(|kv| kv.strip_prefix("token="))
        .unwrap_or("");
    presented.len() == token.len()
        && presented
            .bytes()
            .zip(token.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn connection(stream: TcpStream, token: &str, queue: &InputQueue, wake: &dyn Fn()) {
    // Never batch small records behind Nagle's algorithm.
    let _ = stream.set_nodelay(true);
    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        if token_matches(req.uri().query(), token) {
            Ok(resp)
        } else {
            let mut e = ErrorResponse::new(Some("bad token".to_owned()));
            *e.status_mut() = StatusCode::FORBIDDEN;
            Err(e)
        }
    };
    let Ok(mut ws) = tungstenite::accept_hdr(stream, check) else {
        return;
    };
    serve_socket(&mut ws, queue, wake);
}

fn serve_socket(ws: &mut WebSocket<TcpStream>, queue: &InputQueue, wake: &dyn Fn()) {
    loop {
        match ws.read() {
            Ok(Message::Binary(bytes)) => {
                // Anything that is not one record is ignored: the page sends
                // nothing else.
                let Ok(msg) = InputMessage::decode(&bytes) else {
                    continue;
                };
                if queue.push(msg, Path::WebSocket) == Pushed::Staged {
                    wake();
                }
                let ack = msg.seq.to_le_bytes().to_vec();
                if ws.send(Message::Binary(ack.into())).is_err() {
                    return;
                }
            }
            Ok(Message::Close(_)) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::input::message::{Kind, sample};
    use crate::input::queue::{Clock, Stamped};

    #[test]
    fn token_check() {
        let t = "ab12";
        assert!(token_matches(Some("token=ab12"), t));
        assert!(token_matches(Some("x=1&token=ab12"), t));
        assert!(!token_matches(Some("token=ab13"), t));
        assert!(!token_matches(Some("token=ab1"), t));
        assert!(!token_matches(Some("token=ab123"), t));
        assert!(!token_matches(Some("token="), t));
        assert!(!token_matches(None, t));
        assert!(!token_matches(Some("tok=ab12"), t));
    }

    #[test]
    fn binds_to_loopback_with_a_long_random_token() {
        let (a, la) = WebSocketTransport::bind().unwrap();
        let (b, _lb) = WebSocketTransport::bind().unwrap();
        assert!(la.local_addr().unwrap().ip().is_loopback());
        assert_eq!(a.token().len(), 2 * TOKEN_BYTES);
        assert_ne!(a.token(), b.token());
        assert_eq!(
            a.connect_src().unwrap(),
            format!("ws://127.0.0.1:{}", a.port())
        );
        assert!(a.page_config()["url"].as_str().unwrap().contains(a.token()));
        assert!(IpcTransport(TransportId::Invoke).connect_src().is_none());
    }

    fn drain_until(q: &InputQueue, n: usize) -> Vec<Stamped> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut all = Vec::new();
        let mut out = Vec::new();
        while all.len() < n && Instant::now() < deadline {
            q.drain(&mut out);
            all.append(&mut out);
            thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn rejects_a_wrong_token_and_forwards_with_the_right_one() {
        let queue = Arc::new(InputQueue::new(Clock::new()));
        let (ws, listener) = WebSocketTransport::bind().unwrap();
        // The test thread is the queue's main thread; it promotes by polling.
        ws.serve(listener, queue.clone(), || {}).unwrap();

        let bad = format!("ws://127.0.0.1:{}/?token=nope", ws.port());
        match tungstenite::connect(bad) {
            Err(tungstenite::Error::Http(resp)) => assert_eq!(resp.status(), 403),
            other => panic!("expected 403, got {:?}", other.map(|_| ())),
        }
        let missing = format!("ws://127.0.0.1:{}/", ws.port());
        assert!(tungstenite::connect(missing).is_err());

        let url = ws.page_config()["url"].as_str().unwrap().to_owned();
        let (mut client, _) = tungstenite::connect(url).unwrap();
        for seq in 0..100 {
            let mut m = sample(Kind::PointerMove, seq);
            m.transport = TransportId::WebSocket;
            client
                .send(Message::Binary(m.encode().to_vec().into()))
                .unwrap();
            match client.read().unwrap() {
                Message::Binary(b) => assert_eq!(b.as_ref(), seq.to_le_bytes()),
                other => panic!("{other:?}"),
            }
        }
        // Garbage is ignored and does not close the connection.
        client.send(Message::Binary(vec![1, 2, 3].into())).unwrap();
        client.send(Message::Text("hello".into())).unwrap();
        let mut m = sample(Kind::KeyDown, 100);
        m.transport = TransportId::WebSocket;
        client
            .send(Message::Binary(m.encode().to_vec().into()))
            .unwrap();
        assert!(matches!(client.read().unwrap(), Message::Binary(_)));

        let got = drain_until(&queue, 101);
        assert_eq!(got.len(), 101);
        assert!(
            got.iter()
                .all(|s| !s.on_main_thread && s.path == Path::WebSocket)
        );
        assert!(got.iter().enumerate().all(|(i, s)| s.msg.seq == i as u32));
    }
}
