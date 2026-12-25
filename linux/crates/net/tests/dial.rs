//! One computer dials another by address (Connect by address, Linux to Linux): the first time they pair by digits on both
//! sides; the next time the stored key is found from the host's hello and they reconnect without asking.

use net::host::{dial, serve, Event, HostConfig, Sessions};
use net::store::Store;
use session::{HostPairing, Identity};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

fn id(name: &str) -> Identity {
    Identity { id: format!("{name}-id"), name: name.into(), plat: "linux".into(), app: "3.3.0".into(), caps: vec!["clip".into()], screen: None, hw: None }
}

fn cfg(name: &str, dir: &std::path::Path) -> HostConfig {
    HostConfig { me: Arc::new(Mutex::new(id(name))), store: Arc::new(Mutex::new(Store::open(dir).unwrap())), pairing: Arc::new(Mutex::new(HostPairing { qr_secret: None, confirm: true })) }
}

#[tokio::test]
async fn dial_pairs_then_reconnects_with_the_key() {
    let (hd, cd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (host, me) = (cfg("host", hd.path()), cfg("dialer", cd.path()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (htx, mut hev) = mpsc::unbounded_channel();
    let hs = Sessions::default();
    tokio::spawn(serve(listener, host.clone(), htx, hs.clone()));

    let (ctx, mut cev) = mpsc::unbounded_channel();
    let cs = Sessions::default();
    let first = tokio::spawn(dial("127.0.0.1", port, me.clone(), ctx.clone(), cs.clone()));
    // Both users see the same digits and accept.
    let Some(Event::PairRequest { conn: hc, digits: d1, .. }) = hev.recv().await else { panic!("no host prompt") };
    let Some(Event::PairRequest { conn: cc, digits: d2, .. }) = cev.recv().await else { panic!("no dialer prompt") };
    assert_eq!(d1, d2);
    cs.decide(cc, true);
    hs.decide(hc, true);
    let Some(Event::Ready { peer, paired_now }) = cev.recv().await else { panic!("dialer not ready") };
    assert!(paired_now && peer.id == "host-id");
    let Some(Event::Ready { .. }) = hev.recv().await else { panic!("host not ready") };
    assert_eq!(me.store.lock().unwrap().peer("host-id").and_then(|p| p.addr.clone()), Some(format!("127.0.0.1:{port}")), "the address is kept");

    // End it, dial again: no prompt this time.
    hs.disconnect("dialer-id");
    let _ = first.await;
    while let Ok(Some(e)) = tokio::time::timeout(std::time::Duration::from_millis(300), cev.recv()).await {
        drop(e);
    }
    tokio::spawn(dial("127.0.0.1", port, me.clone(), ctx, cs.clone()));
    match tokio::time::timeout(std::time::Duration::from_secs(5), cev.recv()).await {
        Ok(Some(Event::Ready { paired_now, .. })) => assert!(!paired_now, "reconnected with the stored key"),
        other => panic!("expected ready, got {other:?}"),
    }
}

#[tokio::test]
async fn remote_cancel_ends_the_other_sides_prompt() {
    let (hd, cd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (host, me) = (cfg("host", hd.path()), cfg("dialer", cd.path()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (htx, mut hev) = mpsc::unbounded_channel();
    let hs = Sessions::default();
    tokio::spawn(serve(listener, host.clone(), htx, hs.clone()));

    // 1. Client cancels -> host prompt ends immediately.
    let (ctx, mut cev) = mpsc::unbounded_channel();
    let cs = Sessions::default();
    let first = tokio::spawn(dial("127.0.0.1", port, me.clone(), ctx.clone(), cs.clone()));
    let Some(Event::PairRequest { conn: hc, .. }) = hev.recv().await else { panic!("no host prompt") };
    let Some(Event::PairRequest { conn: cc, .. }) = cev.recv().await else { panic!("no dialer prompt") };
    cs.decide(cc, false);
    match tokio::time::timeout(std::time::Duration::from_secs(3), hev.recv()).await {
        Ok(Some(Event::PairEnded { conn })) => assert_eq!(conn, hc),
        other => panic!("expected host PairEnded after client cancel, got {other:?}"),
    }
    let _ = first.await;
    while let Ok(Some(_)) = tokio::time::timeout(std::time::Duration::from_millis(50), cev.recv()).await {}

    // 2. Host rejects -> client prompt ends immediately.
    let second = tokio::spawn(dial("127.0.0.1", port, me.clone(), ctx, cs.clone()));
    let Some(Event::PairRequest { conn: hc2, .. }) = hev.recv().await else { panic!("no host prompt 2") };
    let Some(Event::PairRequest { conn: cc2, .. }) = cev.recv().await else { panic!("no dialer prompt 2") };
    hs.decide(hc2, false);
    match tokio::time::timeout(std::time::Duration::from_secs(3), cev.recv()).await {
        Ok(Some(Event::PairEnded { conn })) => assert_eq!(conn, cc2),
        other => panic!("expected dialer PairEnded after host reject, got {other:?}"),
    }
    let _ = second.await;
}
