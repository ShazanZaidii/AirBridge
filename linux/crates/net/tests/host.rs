//! The real host on a local socket, with a client built from the same handshake crate: pairing by digits, the
//! encrypted session, pings, and a wrong path.

use crypto::channel::{Channel, INNER_TEXT};
use net::host::{serve, Event, HostConfig, Sessions};
use net::store::Store;
use session::{Client, ClientPairing, HostPairing, Identity, Step};
use futures_util::{SinkExt, StreamExt};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

fn id(name: &str, plat: &str) -> Identity {
    Identity { id: format!("{name}-id"), name: name.into(), plat: plat.into(), app: "3.3.0".into(), caps: vec!["clip".into()], screen: None, hw: None }
}

async fn start() -> (u16, mpsc::UnboundedReceiver<Event>, Sessions, Arc<Mutex<Store>>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(Store::open(dir.path()).unwrap()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg = HostConfig { me: Arc::new(Mutex::new(id("linux", "linux"))), store: store.clone(), pairing: Arc::new(Mutex::new(HostPairing { qr_secret: None, confirm: true })) };
    let (tx, rx) = mpsc::unbounded_channel();
    let sessions = Sessions::default();
    tokio::spawn(serve(listener, cfg, tx, sessions.clone()));
    (port, rx, sessions, store, dir)
}

#[tokio::test]
async fn pair_by_digits_then_talk() {
    let (port, mut events, sessions, store, _dir) = start().await;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/v2")).await.unwrap();
    let mut client = Client::new(id("phone", "android"), None, ClientPairing::Confirm);
    let mut pending = client.start();
    let mut channel: Option<Channel> = None;
    while channel.is_none() {
        for step in std::mem::take(&mut pending) {
            match step {
                Step::Send(v) => ws.send(Message::Text(v.to_string())).await.unwrap(),
                Step::ShowDigits { digits: shown, .. } => {
                    // The host shows the same digits; its user accepts.
                    let Some(Event::PairRequest { conn, digits, peer }) = events.recv().await else { panic!("no prompt") };
                    assert_eq!(digits, shown);
                    assert_eq!(peer.plat, "android");
                    sessions.decide(conn, true);
                    pending.extend(client.decide(true));
                }
                Step::Ready(r) => channel = Some(r.channel),
                Step::Failed(f) => panic!("handshake failed: {f:?}"),
            }
        }
        if channel.is_none() && pending.is_empty() {
            let Some(Ok(Message::Text(t))) = ws.next().await else { panic!("socket closed") };
            pending = client.on_message(&serde_json::from_str(&t).unwrap());
        }
    }
    let mut ch = channel.unwrap();
    let Some(Event::Ready { peer, paired_now }) = events.recv().await else { panic!("not ready") };
    assert!(paired_now && peer.id == "phone-id");
    assert!(store.lock().unwrap().key("phone-id").is_some(), "the pairing key is stored");

    // An encrypted ping gets an encrypted pong; other messages reach the app.
    ws.send(Message::Binary(ch.seal(INNER_TEXT, br#"{"t":"ping","ts":42}"#))).await.unwrap();
    let Some(Ok(Message::Binary(b))) = ws.next().await else { panic!("no pong") };
    let (_, pong) = ch.open(&b).unwrap();
    assert_eq!(std::str::from_utf8(&pong).unwrap(), r#"{"t":"pong","ts":42}"#);
    ws.send(Message::Binary(ch.seal(INNER_TEXT, br#"{"t":"clip","kind":"text","text":"hi"}"#))).await.unwrap();
    let Some(Event::Message { peer, msg }) = events.recv().await else { panic!("no message") };
    assert_eq!((peer.as_str(), msg["text"].as_str()), ("phone-id", Some("hi")));

    // The app talks back.
    assert!(sessions.send("phone-id", serde_json::json!({"t":"clip","kind":"text","text":"from linux"})));
    let Some(Ok(Message::Binary(b))) = ws.next().await else { panic!("nothing from the app") };
    assert!(std::str::from_utf8(&ch.open(&b).unwrap().1).unwrap().contains("from linux"));

    // Plaintext after ready ends the session.
    ws.send(Message::Text("{\"t\":\"clip\"}".into())).await.unwrap();
    loop {
        match events.recv().await {
            Some(Event::Closed { peer, .. }) => { assert_eq!(peer, "phone-id"); break; }
            Some(_) => continue,
            None => panic!("no close"),
        }
    }
    assert!(sessions.connected().is_empty());
}

#[tokio::test]
async fn other_paths_are_refused() {
    let (port, _events, _s, _store, _dir) = start().await;
    let err = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/v1")).await.unwrap_err();
    assert!(err.to_string().contains("404"), "{err}");
}
