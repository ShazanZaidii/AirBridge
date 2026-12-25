//! The WebSocket host (§2.2): accepts connections on `/v2`, runs the handshake (§3), then the encrypted session
//! (§3.6) with liveness (§4). One task per connection; the app hears about everything through [`Event`]s and talks
//! back through [`Sessions`].

use crate::store::{Peer, Store};
use crypto::channel::{Channel, INNER_BINARY, INNER_TEXT};
use protocol::consts::{
    DEAD_AFTER_SECS, HANDSHAKE_TIMEOUT_SECS, PAIR_TIMEOUT_SECS, PING_AFTER_SECS, PORT_COUNT, PORT_FIRST, WS_PATH,
};
use protocol::message::{self, msg, Read};
use session::{Client, ClientPairing, Host, HostPairing, Identity, PeerInfo, Step};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{interval, timeout, Instant};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// What happened, for the app.
#[derive(Debug)]
pub enum Event {
    /// A device wants to pair by numeric comparison: show `digits`, answer with [`Sessions::decide`].
    PairRequest { conn: u64, peer: PeerInfo, digits: String },
    /// A pending pairing prompt ended (remote cancelled, timed out, failed, or finished).
    PairEnded { conn: u64 },
    /// A session is ready (encrypted). `paired_now` = this connection just paired.
    Ready { peer: PeerInfo, paired_now: bool },
    /// A decrypted JSON message (pings are answered here and never reach the app).
    Message { peer: String, msg: Value },
    /// A decrypted binary frame (file chunk, video), starting with its kind byte.
    Binary { peer: String, frame: Vec<u8> },
    /// The session ended. `unpaired` = the peer sent `unpair` (its key is already forgotten here).
    Closed { peer: String, unpaired: bool },
}

enum Out {
    Text(Value),
    Binary(Vec<u8>),
    /// Send `bye` with this reason, then close.
    Bye(&'static str),
}

/// Talking to ready sessions and answering pairing prompts. Cheap to clone.
#[derive(Clone, Default)]
pub struct Sessions {
    live: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Out>>>>,
    prompts: Arc<Mutex<HashMap<u64, oneshot::Sender<bool>>>>,
    /// Where each ready peer connected from (Pro mirroring finds the phone's adb service by it).
    ips: Arc<Mutex<HashMap<String, std::net::IpAddr>>>,
    /// Devices this computer reaches some other way (an iPhone's notifications over Bluetooth): what is sent to them
    /// goes here instead of to a session.
    local: Arc<Mutex<Option<LocalSend>>>,
}

/// Takes a message for a device that has no session; false when it isn't one of its own.
pub type LocalSend = Box<dyn Fn(&str, &Value) -> bool + Send>;

impl Sessions {
    /// The address a ready peer is connected from.
    pub fn ip(&self, peer: &str) -> Option<std::net::IpAddr> {
        self.ips.lock().unwrap().get(peer).copied()
    }
    pub fn set_local(&self, f: LocalSend) {
        *self.local.lock().unwrap() = Some(f);
    }
    /// Sends a JSON message to a ready peer; false when it isn't connected.
    pub fn send(&self, peer: &str, m: Value) -> bool {
        if self.local.lock().unwrap().as_ref().is_some_and(|f| f(peer, &m)) {
            return true;
        }
        self.live.lock().unwrap().get(peer).is_some_and(|tx| tx.send(Out::Text(m)).is_ok())
    }
    /// Sends a binary frame (it starts with its own kind byte) to a ready peer.
    pub fn send_binary(&self, peer: &str, frame: Vec<u8>) -> bool {
        self.live.lock().unwrap().get(peer).is_some_and(|tx| tx.send(Out::Binary(frame)).is_ok())
    }
    pub fn connected(&self) -> Vec<String> {
        self.live.lock().unwrap().keys().cloned().collect()
    }
    /// Ends a session politely (`bye user`).
    pub fn disconnect(&self, peer: &str) {
        if let Some(tx) = self.live.lock().unwrap().get(peer) {
            let _ = tx.send(Out::Bye("user"));
        }
    }
    /// The user's answer to a [`Event::PairRequest`].
    pub fn decide(&self, conn: u64, accept: bool) {
        if let Some(tx) = self.prompts.lock().unwrap().remove(&conn) {
            let _ = tx.send(accept);
        }
    }
}

/// Everything a connection needs.
#[derive(Clone)]
pub struct HostConfig {
    /// This device as new sessions see it (shared: a rename applies to the next hello).
    pub me: Arc<Mutex<Identity>>,
    pub store: Arc<Mutex<Store>>,
    pub pairing: Arc<Mutex<HostPairing>>,
}

/// Binds the first free port of 47632 … 47641 on every interface (§2.2).
pub async fn bind() -> std::io::Result<(TcpListener, u16)> {
    let mut last = None;
    for port in PORT_FIRST..PORT_FIRST + PORT_COUNT {
        match TcpListener::bind(("0.0.0.0", port)).await {
            Ok(l) => return Ok((l, port)),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no port")))
}

static CONN: AtomicU64 = AtomicU64::new(1);

/// Accepts connections forever.
pub async fn serve(listener: TcpListener, cfg: HostConfig, events: mpsc::UnboundedSender<Event>, sessions: Sessions) {
    loop {
        let Ok((tcp, addr)) = listener.accept().await else { continue };
        let (cfg, events, sessions) = (cfg.clone(), events.clone(), sessions.clone());
        let conn = CONN.fetch_add(1, Ordering::Relaxed);
        tokio::spawn(async move {
            if let Err(e) = connection(conn, tcp, addr, cfg, events, sessions).await {
                eprintln!("airbridge: connection from {addr} ended: {e}");
            }
        });
    }
}

type Ws = WebSocketStream<TcpStream>;
type BoxError = Box<dyn std::error::Error + Send + Sync>;

async fn accept(tcp: TcpStream) -> Result<Ws, BoxError> {
    let _ = tcp.set_nodelay(true); // §6.4
    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        if req.uri().path() == WS_PATH {
            Ok(resp)
        } else {
            let mut e = ErrorResponse::new(Some("not found".into()));
            *e.status_mut() = StatusCode::NOT_FOUND;
            Err(e)
        }
    };
    Ok(tokio_tungstenite::accept_hdr_async(tcp, check).await?)
}

async fn connection(conn: u64, tcp: TcpStream, addr: SocketAddr, cfg: HostConfig, events: mpsc::UnboundedSender<Event>, sessions: Sessions) -> Result<(), BoxError> {
    let mut ws = accept(tcp).await?;
    let Some((ready, peer)) = handshake(conn, &mut ws, &cfg, &events, &sessions).await? else { return Ok(()) };
    let ip = match addr.ip() {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(std::net::IpAddr::V6(v6), std::net::IpAddr::V4),
        v4 => v4,
    };
    sessions.ips.lock().unwrap().insert(peer.id.clone(), ip);
    run(ws, ready, peer, cfg, events, sessions).await
}

/// Ensures a shown pairing prompt is always cleared (and `Event::PairEnded` sent) on any exit path
/// of `handshake` / `dial`: remote cancel, disconnect, timeout, failure, or completion.
struct PromptGuard<'a> {
    conn: u64,
    shown: bool,
    sessions: &'a Sessions,
    events: &'a mpsc::UnboundedSender<Event>,
}

impl Drop for PromptGuard<'_> {
    fn drop(&mut self) {
        if self.shown {
            self.sessions.prompts.lock().unwrap().remove(&self.conn);
            let _ = self.events.send(Event::PairEnded { conn: self.conn });
        }
    }
}

/// The handshake: `Some` once ready, `None` when it failed (the socket is closed).
async fn handshake(conn: u64, ws: &mut Ws, cfg: &HostConfig, events: &mpsc::UnboundedSender<Event>, sessions: &Sessions) -> Result<Option<(Channel, PeerInfo)>, BoxError> {
    let pairing = cfg.pairing.lock().unwrap().clone();
    let me = cfg.me.lock().unwrap().clone();
    let mut host = Host::new(me, pairing);
    let mut deadline = Instant::now() + Duration::from_secs(HANDSHAKE_TIMEOUT_SECS);
    let mut prompt: Option<oneshot::Receiver<bool>> = None;
    let mut guard = PromptGuard { conn, shown: false, sessions, events };
    loop {
        let steps = tokio::select! {
            frame = timeout_at(deadline, ws.next()) => {
                let Some(Ok(frame)) = frame? else { return Ok(None) };
                let Message::Text(text) = frame else { continue };
                let Some(m) = message::parse(&text) else { continue };
                if m.t() == Some("pair_start") { deadline = Instant::now() + Duration::from_secs(PAIR_TIMEOUT_SECS); }
                let store = cfg.store.clone();
                host.on_message(&m, move |id| store.lock().unwrap().key(id))
            }
            answer = async { prompt.as_mut().unwrap().await }, if prompt.is_some() => {
                prompt = None;
                host.decide(answer.unwrap_or(false))
            }
        };
        for step in steps {
            match step {
                Step::Send(v) => ws.send(Message::Text(v.to_string())).await?,
                Step::ShowDigits { peer, digits } => {
                    let (tx, rx) = oneshot::channel();
                    sessions.prompts.lock().unwrap().insert(conn, tx);
                    prompt = Some(rx);
                    guard.shown = true;
                    deadline = Instant::now() + Duration::from_secs(PAIR_TIMEOUT_SECS);
                    let _ = events.send(Event::PairRequest { conn, peer, digits });
                }
                Step::Ready(r) => {
                    guard.shown = false;
                    sessions.prompts.lock().unwrap().remove(&conn);
                    if let Some(k) = r.new_key {
                        cfg.store.lock().unwrap().save_peer(&r.peer.id, Peer::new(&r.peer.name, &r.peer.plat, k, r.peer.hw.clone()))?;
                    }
                    let paired_now = r.new_key.is_some();
                    tidy(&cfg, &sessions, &r.peer);
                    let _ = events.send(Event::Ready { peer: r.peer.clone(), paired_now });
                    return Ok(Some((r.channel, r.peer)));
                }
                Step::Failed(_) => {
                    sessions.prompts.lock().unwrap().remove(&conn);
                    let _ = ws.close(None).await;
                    return Ok(None);
                }
            }
        }
    }
}

/// Connects to the device at `addr` (host or IP) and `port` as the client (§3): pairs by numeric comparison when they
/// aren't paired yet (the digits come as [`Event::PairRequest`], answered with [`Sessions::decide`]), then runs the
/// session like any other. Remembers the address, so the app can dial it again. Returns when the session ends.
pub async fn dial(addr: &str, port: u16, cfg: HostConfig, events: mpsc::UnboundedSender<Event>, sessions: Sessions) -> Result<(), BoxError> {
    let tcp = timeout(Duration::from_secs(6), TcpStream::connect((addr, port))).await.map_err(|_| "no answer")??;
    let _ = tcp.set_nodelay(true);
    let host = if addr.contains(':') { format!("[{addr}]") } else { addr.to_string() };
    let (mut ws, _) = tokio_tungstenite::client_async(format!("ws://{host}:{port}{WS_PATH}"), tcp).await?;
    let conn = CONN.fetch_add(1, Ordering::Relaxed);
    let me = cfg.me.lock().unwrap().clone();
    let mut client = Client::new(me, None, ClientPairing::Confirm);
    let mut deadline = Instant::now() + Duration::from_secs(HANDSHAKE_TIMEOUT_SECS);
    let mut prompt: Option<oneshot::Receiver<bool>> = None;
    let mut steps = client.start();
    let (ch, peer) = {
        let mut guard = PromptGuard { conn, shown: false, sessions: &sessions, events: &events };
        'hs: loop {
            for step in std::mem::take(&mut steps) {
                match step {
                    Step::Send(v) => ws.send(Message::Text(v.to_string())).await?,
                    Step::ShowDigits { peer, digits } => {
                        let (tx, rx) = oneshot::channel();
                        sessions.prompts.lock().unwrap().insert(conn, tx);
                        prompt = Some(rx);
                        guard.shown = true;
                        deadline = Instant::now() + Duration::from_secs(PAIR_TIMEOUT_SECS);
                        let _ = events.send(Event::PairRequest { conn, peer, digits });
                    }
                    Step::Ready(r) => {
                        guard.shown = false;
                        sessions.prompts.lock().unwrap().remove(&conn);
                        let mut store = cfg.store.lock().unwrap();
                        let mut p = match (r.new_key, store.peer(&r.peer.id)) {
                            (Some(k), _) => Peer::new(&r.peer.name, &r.peer.plat, k, r.peer.hw.clone()),
                            (None, Some(old)) => old.clone(),
                            (None, None) => return Err("no key".into()),
                        };
                        p.addr = Some(format!("{addr}:{port}"));
                        store.save_peer(&r.peer.id, p)?;
                        drop(store);
                        tidy(&cfg, &sessions, &r.peer);
                        let _ = events.send(Event::Ready { peer: r.peer.clone(), paired_now: r.new_key.is_some() });
                        break 'hs (r.channel, r.peer);
                    }
                    Step::Failed(f) => {
                        sessions.prompts.lock().unwrap().remove(&conn);
                        let _ = ws.close(None).await;
                        return Err(match f {
                            session::Fail::Refused(r) if r == "rejected" => "pairing was declined".into(),
                            session::Fail::Refused(r) => format!("refused ({r})").into(),
                            session::Fail::Protocol(p) => p.into(),
                        });
                    }
                }
            }
            steps = tokio::select! {
                frame = timeout_at(deadline, ws.next()) => {
                    let Some(Ok(frame)) = frame? else { return Err("closed during the handshake".into()) };
                    let Message::Text(text) = frame else { continue };
                    let Some(m) = message::parse(&text) else { continue };
                    if m.t() == Some("hello") {
                        let key = m.s("id").and_then(|id| cfg.store.lock().unwrap().key(id));
                        client.set_stored_key(key);
                    }
                    client.on_message(&m)
                }
                answer = async { prompt.as_mut().unwrap().await }, if prompt.is_some() => {
                    prompt = None;
                    client.decide(answer.unwrap_or(false))
                }
            };
        }
    };
    run(ws, ch, peer, cfg, events, sessions).await
}

async fn timeout_at<F: std::future::Future>(deadline: Instant, f: F) -> Result<F::Output, BoxError> {
    Ok(timeout(deadline.saturating_duration_since(Instant::now()), f).await.map_err(|_| "handshake timed out")?)
}

/// The encrypted session until either side ends it.
async fn run(mut ws: Ws, mut ch: Channel, peer: PeerInfo, cfg: HostConfig, events: mpsc::UnboundedSender<Event>, sessions: Sessions) -> Result<(), BoxError> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    // §3.4: a newer session from the same device replaces the old one.
    if let Some(old) = sessions.live.lock().unwrap().insert(peer.id.clone(), tx.clone()) {
        let _ = old.send(Out::Bye("replaced"));
    }
    let mut last_in = Instant::now();
    let mut last_out = Instant::now();
    let mut tick = interval(Duration::from_secs(1));
    let mut unpaired = false;
    let result: Result<(), BoxError> = loop {
        tokio::select! {
            frame = ws.next() => {
                let Some(Ok(frame)) = frame else { break Ok(()) };
                last_in = Instant::now();
                match frame {
                    Message::Binary(b) => {
                        let (inner, payload) = match ch.open(&b) {
                            Ok(x) => x,
                            Err(e) => break Err(format!("bad envelope: {e}").into()),
                        };
                        if inner == INNER_BINARY {
                            let _ = events.send(Event::Binary { peer: peer.id.clone(), frame: payload });
                            continue;
                        }
                        if inner != INNER_TEXT { continue; }
                        let Some(m) = std::str::from_utf8(&payload).ok().and_then(message::parse) else { continue };
                        match m.t() {
                            Some("ping") => {
                                let pong = msg("pong").value("ts", m.get("ts").cloned().unwrap_or(Value::Null)).build();
                                ws.send(Message::Binary(ch.seal(INNER_TEXT, pong.to_string().as_bytes()))).await?;
                                last_out = Instant::now();
                            }
                            Some("pong") => {}
                            Some("bye") => break Ok(()),
                            Some("unpair") => {
                                cfg.store.lock().unwrap().forget(&peer.id)?;
                                unpaired = true;
                                break Ok(());
                            }
                            _ => { let _ = events.send(Event::Message { peer: peer.id.clone(), msg: m }); }
                        }
                    }
                    // §1 rule 5: nothing travels in the clear after ready.
                    Message::Text(_) => {
                        let bye = msg("bye").str("reason", "error").build();
                        let _ = ws.send(Message::Binary(ch.seal(INNER_TEXT, bye.to_string().as_bytes()))).await;
                        break Err("plaintext after ready".into());
                    }
                    Message::Close(_) => break Ok(()),
                    _ => {}
                }
            }
            out = rx.recv() => {
                let Some(out) = out else { break Ok(()) };
                last_out = Instant::now();
                match out {
                    Out::Text(v) => ws.send(Message::Binary(ch.seal(INNER_TEXT, v.to_string().as_bytes()))).await?,
                    Out::Binary(f) => ws.send(Message::Binary(ch.seal(INNER_BINARY, &f))).await?,
                    Out::Bye(reason) => {
                        let bye = msg("bye").str("reason", reason).build();
                        let _ = ws.send(Message::Binary(ch.seal(INNER_TEXT, bye.to_string().as_bytes()))).await;
                        break Ok(());
                    }
                }
            }
            _ = tick.tick() => {
                if last_in.elapsed() >= Duration::from_secs(DEAD_AFTER_SECS) { break Err("peer went silent".into()); }
                if last_out.elapsed() >= Duration::from_secs(PING_AFTER_SECS) {
                    let ping = msg("ping").num("ts", now_ms()).build();
                    ws.send(Message::Binary(ch.seal(INNER_TEXT, ping.to_string().as_bytes()))).await?;
                    last_out = Instant::now();
                }
            }
        }
    };
    let _ = ws.close(None).await;
    {
        let mut live = sessions.live.lock().unwrap();
        if live.get(&peer.id).is_some_and(|cur| cur.same_channel(&tx)) {
            live.remove(&peer.id);
        }
    }
    let _ = events.send(Event::Closed { peer: peer.id, unpaired });
    result
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A device just connected: entries of its earlier installs (same fingerprint, a new id each time) are dead, so they go.
fn tidy(cfg: &HostConfig, sessions: &Sessions, peer: &PeerInfo) {
    let connected = sessions.connected();
    match cfg.store.lock().unwrap().tidy(&peer.id, peer.hw.as_deref(), &peer.hw_also, &connected) {
        Ok(gone) => {
            for g in gone {
                eprintln!("airbridge: paired entry {g} is an earlier install of {}: removed", peer.name);
            }
        }
        Err(e) => eprintln!("airbridge: tidying paired devices failed: {e}"),
    }
}
