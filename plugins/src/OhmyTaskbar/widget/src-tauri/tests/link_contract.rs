//! Contract test for link.rs (the only test in this crate). Starts `Link::serve` on an ephemeral
//! port (127.0.0.1:0) and talks to it with tokio-tungstenite clients. No Tauri involved.

use std::{net::SocketAddr, time::Duration};

use futures_util::{SinkExt, StreamExt};
use ohmy_widget_lib::link::{Link, Snapshot};
use tokio::{net::{TcpListener, TcpStream}, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Error, Message},
    MaybeTlsStream, WebSocketStream,
};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

const GOOD_ORIGIN: &str = "orpheus://orpheus";

async fn start() -> (Link, SocketAddr) {
    let link = Link::new(|_| {});
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = link.clone();
    tokio::spawn(async move { serving.serve(listener).await });
    (link, addr)
}

async fn connect(addr: SocketAddr, origin: Option<&str>) -> Result<Client, Error> {
    let mut req = format!("ws://{addr}").into_client_request().unwrap();
    if let Some(o) = origin {
        req.headers_mut().insert("Origin", o.parse().unwrap());
    }
    connect_async(req).await.map(|(ws, _)| ws)
}

fn hello(proto: u32) -> Message {
    Message::text(format!(
        r#"{{"type":"hello","proto":{proto},"adapter":{{"ok":true,"failed":[]}}}}"#
    ))
}

fn track(title: &str) -> Message {
    Message::text(format!(
        r#"{{"type":"track","title":"{title}","artists":["a"],"coverUrl":"","durationSec":200,"liked":false,"playing":true,"canLike":true}}"#
    ))
}

/// Poll `f` on the snapshot until it holds (2 s max).
async fn eventually(link: &Link, what: &str, f: impl Fn(&Snapshot) -> bool) {
    for _ in 0..40 {
        if f(&link.snapshot()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// True once the server has closed the connection (2 s max).
async fn closed_by_server(ws: &mut Client) -> bool {
    timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return true,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .unwrap_or(false)
}

#[tokio::test]
async fn handshake_rejects_missing_or_foreign_origin() {
    let (_link, addr) = start().await;
    assert!(connect(addr, None).await.is_err(), "no Origin must be refused");
    assert!(connect(addr, Some("http://evil.example")).await.is_err(), "foreign Origin must be refused");
}

#[tokio::test]
async fn hello_with_proto_2_closes_the_connection() {
    let (link, addr) = start().await;
    let mut ws = connect(addr, Some(GOOD_ORIGIN)).await.unwrap();
    ws.send(hello(2)).await.unwrap();
    assert!(closed_by_server(&mut ws).await);
    assert!(link.snapshot().hello.is_none());
    assert!(!*link.connected_rx().borrow());
}

#[tokio::test]
async fn second_connection_replaces_first() {
    let (link, addr) = start().await;
    let mut first = connect(addr, Some(GOOD_ORIGIN)).await.unwrap();
    first.send(hello(1)).await.unwrap();
    first.send(track("A")).await.unwrap();
    eventually(&link, "first track", |s| s.track.as_ref().is_some_and(|t| t.title == "A")).await;

    let mut second = connect(addr, Some(GOOD_ORIGIN)).await.unwrap();
    second.send(hello(1)).await.unwrap();
    second.send(track("B")).await.unwrap();
    assert!(closed_by_server(&mut first).await);
    eventually(&link, "second track", |s| s.track.as_ref().is_some_and(|t| t.title == "B")).await;
    // the replaced connection's detach must not clear the new connection's snapshot
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(link.snapshot().track.is_some_and(|t| t.title == "B"));
    assert!(*link.connected_rx().borrow());
}

#[tokio::test]
async fn disconnect_clears_track() {
    let (link, addr) = start().await;
    let mut ws = connect(addr, Some(GOOD_ORIGIN)).await.unwrap();
    ws.send(hello(1)).await.unwrap();
    ws.send(track("A")).await.unwrap();
    eventually(&link, "track", |s| s.track.is_some()).await;
    assert!(*link.connected_rx().borrow());
    drop(ws);
    eventually(&link, "cleared", |s| s.track.is_none() && s.hello.is_none()).await;
    assert!(!*link.connected_rx().borrow());
}
