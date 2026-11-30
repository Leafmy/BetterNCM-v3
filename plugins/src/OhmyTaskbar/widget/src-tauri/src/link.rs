//! WS server for the plugin (spec 5.1, 5.3, 5.5). Knows nothing about windows or Win32.
//!
//! Owns: `Snapshot` + the one live plugin connection. The Origin rule and the protocol-version
//! rule live here and nowhere else (spec 5.6).
//! Outputs (no Tauri types, so tests/link_contract.rs can drive it):
//!   - `FromPlugin` messages -> the callback given to `Link::new` (called outside the lock)
//!   - connected flag        -> `Link::connected_rx()` (a watch; read by taskbar.rs for `Presence`)

use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
};

pub const PORT: u16 = 27631;
const PROTO: u32 = 1;

// ---- protocol v1 (spec 5.3) ----

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Adapter {
    pub ok: bool,
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub proto: u32,
    pub adapter: Adapter,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub title: String,
    pub artists: Vec<String>,
    pub cover_url: String,
    pub duration_sec: f64,
    pub liked: bool,
    pub playing: bool,
    pub can_like: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricLine {
    pub t: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub pos_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub playing: bool,
    pub liked: bool,
}

/// plugin -> widget. `{"type":"hello", ...fields}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FromPlugin {
    Hello(Hello),
    Track(Track),
    Lyrics(Lyrics),
    Progress(Progress),
    Status(Status),
    /// A command had no effect (transient notice): forwarded to the UI, never stored.
    Adapter(Adapter),
}

/// widget -> plugin command. UI passes `{"op":"toggle"}` / `{"op":"seek","posSec":12.5}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Cmd {
    Toggle,
    Prev,
    Next,
    Like,
    ShowMain,
    #[serde(rename_all = "camelCase")]
    Seek { pos_sec: f64 },
}

/// On the wire: `{"type":"cmd","op":...}`. Only `Cmd` is ever sent.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToPlugin {
    Cmd(Cmd),
}

/// What the UI replays after a reload. Cleared whole on disconnect and on connection replacement.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub hello: Option<Hello>,
    pub track: Option<Track>,
    pub lyrics: Option<Lyrics>,
    pub last_progress: Option<Progress>,
}

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("plugin not connected")]
    NotConnected,
}

// ---- server ----

struct Conn {
    id: u64,
    /// serialized `ToPlugin` frames for the connection task to write. Dropping this sender ends that
    /// task, which closes the socket (this is how a replaced connection is closed).
    cmd_tx: mpsc::UnboundedSender<String>,
}

struct Inner {
    snapshot: Snapshot,
    conn: Option<Conn>,
    next_id: u64,
}

struct Shared {
    inner: Mutex<Inner>,
    /// `snapshot.hello.is_some()`, published on change only.
    connected: watch::Sender<bool>,
    emit: Box<dyn Fn(FromPlugin) + Send + Sync>,
}

impl Shared {
    fn publish(&self, snapshot: &Snapshot) {
        let next = snapshot.hello.is_some();
        self.connected.send_if_modified(|cur| std::mem::replace(cur, next) != next);
    }

    /// The hello frame has been validated by the caller. Under the lock: drop the previous connection
    /// (its late frames are then ignored by id), reset the Snapshot, store the hello, publish connected.
    /// Then (outside the lock) emit the hello. Returns the new connection id.
    fn attach(&self, hello: Hello, cmd_tx: mpsc::UnboundedSender<String>) -> u64 {
        let id = {
            let mut g = self.inner.lock().unwrap();
            g.next_id += 1;
            let id = g.next_id;
            g.conn = Some(Conn { id, cmd_tx });
            g.snapshot = Snapshot::default();
            apply(&mut g.snapshot, &FromPlugin::Hello(hello.clone()));
            self.publish(&g.snapshot);
            id
        };
        (self.emit)(FromPlugin::Hello(hello));
        id
    }

    /// Ignored unless `id` is the current connection. Under the lock: `apply` to the Snapshot; then
    /// (outside the lock) emit.
    fn on_msg(&self, id: u64, msg: FromPlugin) {
        {
            let mut g = self.inner.lock().unwrap();
            if g.conn.as_ref().map(|c| c.id) != Some(id) {
                return;
            }
            apply(&mut g.snapshot, &msg);
        }
        (self.emit)(msg);
    }

    /// Ignored unless `id` is current. Under the lock: clear the whole Snapshot, drop the conn, publish disconnected.
    fn detach(&self, id: u64) {
        let mut g = self.inner.lock().unwrap();
        if g.conn.as_ref().map(|c| c.id) != Some(id) {
            return;
        }
        g.conn = None;
        g.snapshot = Snapshot::default();
        self.publish(&g.snapshot);
    }
}

#[derive(Clone)]
pub struct Link(Arc<Shared>);

impl Link {
    /// `emit` receives every accepted `FromPlugin` message, in order, outside the lock.
    pub fn new(emit: impl Fn(FromPlugin) + Send + Sync + 'static) -> Link {
        let (connected, _) = watch::channel(false);
        Link(Arc::new(Shared {
            inner: Mutex::new(Inner { snapshot: Snapshot::default(), conn: None, next_id: 0 }),
            connected,
            emit: Box::new(emit),
        }))
    }

    /// Accept loop; each socket gets `handle_conn`. Accept errors are logged and the loop continues.
    pub async fn serve(&self, listener: TcpListener) {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(handle_conn(self.0.clone(), stream));
                }
                Err(e) => {
                    log::warn!("link: accept failed: {e}");
                }
            }
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.0.inner.lock().unwrap().snapshot.clone()
    }

    pub fn connected_rx(&self) -> watch::Receiver<bool> {
        self.0.connected.subscribe()
    }

    /// UI -> plugin.
    pub fn send(&self, cmd: Cmd) -> Result<(), LinkError> {
        let frame = serde_json::to_string(&ToPlugin::Cmd(cmd)).expect("Cmd serializes");
        let g = self.0.inner.lock().unwrap();
        let conn = g.conn.as_ref().ok_or(LinkError::NotConnected)?;
        conn.cmd_tx.send(frame).map_err(|_| LinkError::NotConnected)
    }
}

/// I/O only. Handshake (Origin check: only `orpheus://...`, spec 5.6; 403 on failure) -> first frame must be hello
/// with proto == PROTO (otherwise close) -> `attach` -> loop { read frame -> `on_msg`; cmd_tx frames -> write }
/// -> `detach`.
// the handshake callback's Err type is fixed by tungstenite
#[allow(clippy::result_large_err)]
async fn handle_conn(shared: Arc<Shared>, stream: TcpStream) {
    use tokio_tungstenite::tungstenite::{
        handshake::server::{ErrorResponse, Request, Response},
        http::StatusCode,
        Message,
    };

    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let origin = req.headers().get("origin").and_then(|v| v.to_str().ok());
        if origin.is_some_and(|o| o.starts_with("orpheus://")) {
            Ok(resp)
        } else {
            log::warn!("link: handshake refused, Origin = {origin:?}");
            let mut e = ErrorResponse::new(Some("forbidden origin".to_string()));
            *e.status_mut() = StatusCode::FORBIDDEN;
            Err(e)
        }
    };
    let ws = match tokio_tungstenite::accept_hdr_async(stream, check).await {
        Ok(ws) => ws,
        Err(e) => {
            log::debug!("link: handshake failed: {e}");
            return;
        }
    };
    let (mut sink, mut source) = ws.split();

    let hello = match source.next().await {
        Some(Ok(Message::Text(t))) => match serde_json::from_str::<FromPlugin>(t.as_str()) {
            Ok(FromPlugin::Hello(h)) if h.proto == PROTO => h,
            _ => {
                log::warn!("link: first frame is not a hello with proto {PROTO}, closing");
                let _ = sink.close().await;
                return;
            }
        },
        _ => return,
    };

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<String>();
    let id = shared.attach(hello, cmd_tx);
    log::info!("link: plugin connected (conn {id})");
    loop {
        tokio::select! {
            frame = source.next() => match frame {
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<FromPlugin>(t.as_str()) {
                    Ok(m) => shared.on_msg(id, m),
                    Err(e) => log::warn!("link: bad frame ignored: {e}"),
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            out = cmd_rx.recv() => match out {
                Some(s) => {
                    if sink.send(Message::text(s)).await.is_err() {
                        break;
                    }
                }
                // sender dropped: this connection was replaced
                None => {
                    let _ = sink.close().await;
                    break;
                }
            },
        }
    }
    shared.detach(id);
    log::info!("link: plugin disconnected (conn {id})");
}

/// Snapshot update per message kind. `Adapter` is a transient notice and changes nothing.
fn apply(snapshot: &mut Snapshot, msg: &FromPlugin) {
    match msg {
        FromPlugin::Hello(h) => snapshot.hello = Some(h.clone()),
        FromPlugin::Track(t) => snapshot.track = Some(t.clone()),
        FromPlugin::Lyrics(l) => snapshot.lyrics = Some(l.clone()),
        FromPlugin::Progress(p) => snapshot.last_progress = Some(p.clone()),
        FromPlugin::Status(s) => {
            if let Some(t) = snapshot.track.as_mut() {
                t.playing = s.playing;
                t.liked = s.liked;
            }
        }
        FromPlugin::Adapter(_) => {}
    }
}
