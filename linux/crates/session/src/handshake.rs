use crypto::channel::Channel;
use crypto::handshake::{self as hs, Ephemeral};
use protocol::consts::VERSION;
use protocol::message::{msg, Read};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;
use serde_json::Value;

/// Who this device is (`hello` fields, §2.1 / §3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub plat: String,
    pub app: String,
    pub caps: Vec<String>,
    /// Pixel size of the screen (`hello.screen`), when known.
    pub screen: Option<(u32, u32)>,
    /// `hello.hw`: a fingerprint of this computer that survives reinstalling AirBridge (§3.1), so the other devices
    /// replace the entry of an earlier install instead of keeping one dead entry per reinstall.
    pub hw: Option<String>,
}

/// The other device, from its `hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub plat: String,
    pub caps: Vec<String>,
    pub hw: Option<String>,
    /// `hello.hw_also`: older fingerprints of the same device; entries saved under them are earlier installs too.
    pub hw_also: Vec<String>,
    /// `hello.form`: "tv" from an Android TV (protocol §3.1, #52), else None. Only for how the device is shown.
    pub form: Option<String>,
}

/// The handshake finished: the encrypted channel and, after a pairing, the key to store under `peer.id`.
pub struct Ready {
    pub peer: PeerInfo,
    pub channel: Channel,
    /// `Some` when this handshake paired (store it); `None` when it authenticated with a stored key.
    pub new_key: Option<[u8; 32]>,
}

/// Why a handshake ended (the protocol's `auth_fail` / `pair_fail` reasons, plus local ones).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// Sent or received `auth_fail` / `pair_fail` with this reason.
    Refused(String),
    /// The peer broke the protocol (bad hello, bad MAC from a host, unexpected message).
    Protocol(&'static str),
}

pub enum Step {
    Send(Value),
    /// Confirm pairing: show these digits for `peer`; the user's answer goes to `decide`.
    ShowDigits { peer: PeerInfo, digits: String },
    Ready(Box<Ready>),
    /// The handshake failed; any message to send went out as an earlier `Send`. Close the socket.
    Failed(Fail),
}

struct Hello {
    peer: PeerInfo,
    nonce: Vec<u8>,
    pk: Vec<u8>,
    paired: Option<bool>,
}

fn read_hello(m: &Value) -> Result<Hello, Fail> {
    if m.t() != Some("hello") {
        return Err(Fail::Protocol("expected hello"));
    }
    if m.u("v") != Some(VERSION) {
        return Err(Fail::Refused("version".into()));
    }
    let id = m.s("id").filter(|s| !s.is_empty() && s.len() <= 64).ok_or(Fail::Protocol("hello without id"))?;
    let nonce = m.s("nonce").and_then(|s| B64.decode(s).ok()).filter(|n| (8..=64).contains(&n.len()));
    let pk = m.s("pk").and_then(|s| B64.decode(s).ok()).filter(|p| hs::parse_public(p).is_some());
    let (Some(nonce), Some(pk)) = (nonce, pk) else { return Err(Fail::Refused("bad_hello".into())) };
    let caps = m.get("caps").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    Ok(Hello {
        peer: PeerInfo {
            id: id.into(),
            name: m.s("name").unwrap_or("").chars().take(80).collect(),
            plat: m.s("plat").unwrap_or("").into(),
            caps,
            hw: m.s("hw").filter(|h| h.len() <= 64).map(String::from),
            hw_also: m.get("hw_also").and_then(|a| a.as_array()).map(|a| a.iter().take(4).filter_map(|v| v.as_str()).filter(|h| !h.is_empty() && h.len() <= 64).map(String::from).collect()).unwrap_or_default(),
            form: m.s("form").filter(|f| f.len() <= 16).map(String::from),
        },
        nonce,
        pk,
        paired: m.b("paired"),
    })
}

fn hello(me: &Identity, nonce: &[u8], pk: &[u8], paired: Option<bool>) -> Value {
    let mut b = msg("hello")
        .num("v", VERSION)
        .str("id", &me.id)
        .str("name", &me.name)
        .str("plat", &me.plat)
        .str("app", &me.app)
        .value("caps", Value::from(me.caps.clone()))
        .str("nonce", B64.encode(nonce))
        .str("pk", B64.encode(pk));
    if let Some(p) = paired {
        b = b.bool("paired", p);
    }
    if let Some((w, h)) = me.screen {
        b = b.value("screen", serde_json::json!({"w": w, "h": h}));
    }
    if let Some(hw) = &me.hw {
        b = b.str("hw", hw);
    }
    b.build()
}

fn nonce16() -> [u8; 16] {
    let mut n = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut n);
    n
}

fn mac_of(m: &Value, k: &str) -> Option<Vec<u8>> {
    m.s(k).and_then(|s| B64.decode(s).ok())
}

/// The secrets both sides derive once both `hello`s are known.
struct Shared {
    z: [u8; 32],
    t: Vec<u8>,
    c_nonce: Vec<u8>,
    h_nonce: Vec<u8>,
    client_id: String,
    host_id: String,
}

impl Shared {
    fn channel(&self, host: bool) -> Channel {
        let (c2h, h2c) = hs::session_keys(&self.z, &self.c_nonce, &self.h_nonce, &self.t);
        if host { Channel::new(&h2c, &c2h) } else { Channel::new(&c2h, &h2c) }
    }
    fn confirm_key(&self) -> [u8; 32] {
        hs::confirm_pair_key(&self.z, &self.c_nonce, &self.h_nonce, &self.client_id, &self.host_id)
    }
    fn digits(&self) -> String {
        hs::confirm_digits(&self.z, &self.t)
    }
}

// ------------------------------------------------------------------------------------------------ host

/// What the host allows for devices it doesn't know yet.
#[derive(Clone)]
pub struct HostPairing {
    /// The secret in the QR currently shown (mode `qr`), if any.
    pub qr_secret: Option<[u8; 32]>,
    /// Whether `confirm` pairing is offered at all.
    pub confirm: bool,
}

/// The host side of one connection.
pub struct Host {
    me: Identity,
    pairing: HostPairing,
    eph: Ephemeral,
    nonce: [u8; 16],
    state: HostState,
}

enum HostState {
    WaitHello,
    /// Hello exchanged; the stored key for this peer, if paired.
    Hello { peer: PeerInfo, shared: Shared, key: Option<[u8; 32]> },
    /// Confirm pairing in progress: the user's answer and the client's proof, in either order.
    Confirming { peer: PeerInfo, shared: Shared, accepted: Option<bool>, proof: Option<Vec<u8>> },
    Done,
}

impl Host {
    pub fn new(me: Identity, pairing: HostPairing) -> Host {
        Host { me, pairing, eph: Ephemeral::generate(), nonce: nonce16(), state: HostState::WaitHello }
    }

    /// The handshake is waiting for the user to answer a confirm prompt (the 60 s timeout applies).
    pub fn awaiting_user(&self) -> bool {
        matches!(self.state, HostState::Confirming { accepted: None, .. })
    }

    fn fail(&mut self, kind: &str, reason: &str) -> Vec<Step> {
        self.state = HostState::Done;
        vec![Step::Send(msg(kind).str("reason", reason).build()), Step::Failed(Fail::Refused(reason.into()))]
    }

    /// A text message from the client. `key_for` looks up a stored key by peer id.
    pub fn on_message(&mut self, m: &Value, key_for: impl Fn(&str) -> Option<[u8; 32]>) -> Vec<Step> {
        match std::mem::replace(&mut self.state, HostState::Done) {
            HostState::WaitHello => {
                let h = match read_hello(m) {
                    Ok(h) => h,
                    Err(Fail::Refused(r)) => return self.fail("auth_fail", &r),
                    Err(f) => return vec![Step::Failed(f)],
                };
                let Some(z) = self.eph.shared_secret(&h.pk) else { return self.fail("auth_fail", "bad_hello") };
                let t = hs::transcript(&h.nonce, &self.nonce, &h.peer.id, &self.me.id, &h.pk, &self.eph.public_bytes());
                let shared = Shared { z, t, c_nonce: h.nonce, h_nonce: self.nonce.to_vec(), client_id: h.peer.id.clone(), host_id: self.me.id.clone() };
                let key = key_for(&h.peer.id);
                let out = hello(&self.me, &self.nonce, &self.eph.public_bytes(), Some(key.is_some()));
                self.state = HostState::Hello { peer: h.peer, shared, key };
                vec![Step::Send(out)]
            }
            HostState::Hello { peer, shared, key } => match m.t() {
                Some("auth") => {
                    let Some(k) = key else { return self.fail("auth_fail", "unpaired") };
                    let ok = mac_of(m, "mac").is_some_and(|mac| hs::mac_equals(&mac, &hs::auth_mac(&k, &shared.t)));
                    if !ok {
                        return self.fail("auth_fail", "bad_mac");
                    }
                    let ack = msg("auth_ok").str("mac", B64.encode(hs::auth_ack_mac(&k, &shared.t))).build();
                    vec![Step::Send(ack), Step::Ready(Box::new(Ready { channel: shared.channel(true), peer, new_key: None }))]
                }
                Some("pair_start") if m.s("mode") == Some("confirm") => self.start_confirm(peer, shared, None),
                Some("pair") => match m.s("mode").unwrap_or("qr") {
                    "qr" => {
                        let Some(secret) = self.pairing.qr_secret else { return self.fail("pair_fail", "not_pairing") };
                        let k = hs::qr_pair_key(&secret, &shared.client_id, &shared.host_id);
                        if !mac_of(m, "proof").is_some_and(|p| hs::mac_equals(&p, &hs::pair_proof(&k, &shared.t))) {
                            return self.fail("pair_fail", "bad_proof");
                        }
                        let ack = msg("pair_ok").str("proof", B64.encode(hs::pair_ack_proof(&k, &shared.t))).build();
                        vec![Step::Send(ack), Step::Ready(Box::new(Ready { channel: shared.channel(true), peer, new_key: Some(k) }))]
                    }
                    "confirm" => self.start_confirm(peer, shared, mac_of(m, "proof")), // implicit start
                    _ => self.fail("pair_fail", "bad_proof"),
                },
                _ => vec![Step::Failed(Fail::Protocol("unexpected message before ready"))],
            },
            HostState::Confirming { peer, shared, accepted, .. } => {
                if m.t() == Some("bye") {
                    return vec![Step::Failed(Fail::Refused("cancelled".into()))];
                }
                if m.t() != Some("pair") || m.s("mode").unwrap_or("qr") != "confirm" {
                    return vec![Step::Failed(Fail::Protocol("unexpected message while confirming"))];
                }
                self.state = HostState::Confirming { peer, shared, accepted, proof: mac_of(m, "proof") };
                self.finish_confirm()
            }
            HostState::Done => vec![Step::Failed(Fail::Protocol("handshake already over"))],
        }
    }

    fn start_confirm(&mut self, peer: PeerInfo, shared: Shared, proof: Option<Vec<u8>>) -> Vec<Step> {
        if !self.pairing.confirm {
            return self.fail("pair_fail", "not_pairing");
        }
        let show = Step::ShowDigits { peer: peer.clone(), digits: shared.digits() };
        self.state = HostState::Confirming { peer, shared, accepted: None, proof };
        vec![show]
    }

    /// The host's user answered the confirm prompt.
    pub fn decide(&mut self, accept: bool) -> Vec<Step> {
        match &mut self.state {
            HostState::Confirming { accepted, .. } if accepted.is_none() => *accepted = Some(accept),
            _ => return vec![],
        }
        self.finish_confirm()
    }

    fn finish_confirm(&mut self) -> Vec<Step> {
        let HostState::Confirming { accepted, proof, .. } = &self.state else { return vec![] };
        match (accepted, proof) {
            (Some(false), _) => self.fail("pair_fail", "rejected"),
            (Some(true), Some(_)) => {
                let HostState::Confirming { peer, shared, proof: Some(p), .. } = std::mem::replace(&mut self.state, HostState::Done) else { unreachable!() };
                let k = shared.confirm_key();
                if !hs::mac_equals(&p, &hs::pair_proof(&k, &shared.t)) {
                    return self.fail("pair_fail", "bad_proof");
                }
                let ack = msg("pair_ok").str("proof", B64.encode(hs::pair_ack_proof(&k, &shared.t))).build();
                vec![Step::Send(ack), Step::Ready(Box::new(Ready { channel: shared.channel(true), peer, new_key: Some(k) }))]
            }
            _ => vec![], // still waiting for the other half
        }
    }
}

// ------------------------------------------------------------------------------------------------ client

/// How the client pairs with a host it has no key for.
#[derive(Clone)]
pub enum ClientPairing {
    /// From a scanned QR / link: its secret.
    Qr([u8; 32]),
    /// Numeric comparison: both users confirm the same 6 digits.
    Confirm,
}

/// The client side of one connection.
pub struct Client {
    me: Identity,
    stored_key: Option<[u8; 32]>,
    pairing: ClientPairing,
    eph: Ephemeral,
    nonce: [u8; 16],
    state: ClientState,
}

enum ClientState {
    Start,
    WaitHello,
    WaitAuth { peer: PeerInfo, shared: Shared, key: [u8; 32] },
    /// Confirm: the digits are shown, waiting for our user.
    ConfirmUser { peer: PeerInfo, shared: Shared },
    WaitPair { peer: PeerInfo, shared: Shared, key: [u8; 32] },
    Done,
}

impl Client {
    /// `stored_key` = our key for this host if paired before.
    pub fn new(me: Identity, stored_key: Option<[u8; 32]>, pairing: ClientPairing) -> Client {
        Client { me, stored_key, pairing, eph: Ephemeral::generate(), nonce: nonce16(), state: ClientState::Start }
    }

    /// Our key for the host, once its `hello` says who it is (dialled by address, its id wasn't known before).
    pub fn set_stored_key(&mut self, key: Option<[u8; 32]>) {
        self.stored_key = key;
    }

    /// The first message: our `hello`.
    pub fn start(&mut self) -> Vec<Step> {
        self.state = ClientState::WaitHello;
        vec![Step::Send(hello(&self.me, &self.nonce, &self.eph.public_bytes(), None))]
    }

    pub fn on_message(&mut self, m: &Value) -> Vec<Step> {
        match std::mem::replace(&mut self.state, ClientState::Done) {
            ClientState::WaitHello => {
                let h = match read_hello(m) {
                    Ok(h) => h,
                    Err(f) => return vec![Step::Failed(f)],
                };
                let Some(z) = self.eph.shared_secret(&h.pk) else { return vec![Step::Failed(Fail::Protocol("bad host key"))] };
                let t = hs::transcript(&self.nonce, &h.nonce, &self.me.id, &h.peer.id, &self.eph.public_bytes(), &h.pk);
                let shared = Shared { z, t, c_nonce: self.nonce.to_vec(), h_nonce: h.nonce, client_id: self.me.id.clone(), host_id: h.peer.id.clone() };
                let peer = h.peer;
                match (self.stored_key, h.paired == Some(true)) {
                    (Some(k), true) => {
                        let auth = msg("auth").str("mac", B64.encode(hs::auth_mac(&k, &shared.t))).build();
                        self.state = ClientState::WaitAuth { peer, shared, key: k };
                        vec![Step::Send(auth)]
                    }
                    _ => match self.pairing.clone() {
                        ClientPairing::Qr(secret) => {
                            let k = hs::qr_pair_key(&secret, &shared.client_id, &shared.host_id);
                            let pair = msg("pair").str("mode", "qr").str("proof", B64.encode(hs::pair_proof(&k, &shared.t))).build();
                            self.state = ClientState::WaitPair { peer, shared, key: k };
                            vec![Step::Send(pair)]
                        }
                        ClientPairing::Confirm => {
                            let show = Step::ShowDigits { peer: peer.clone(), digits: shared.digits() };
                            self.state = ClientState::ConfirmUser { peer, shared };
                            vec![Step::Send(msg("pair_start").str("mode", "confirm").build()), show]
                        }
                    },
                }
            }
            ClientState::WaitAuth { peer, shared, key } => match m.t() {
                Some("auth_ok") if mac_of(m, "mac").is_some_and(|mac| hs::mac_equals(&mac, &hs::auth_ack_mac(&key, &shared.t))) => {
                    vec![Step::Ready(Box::new(Ready { channel: shared.channel(false), peer, new_key: None }))]
                }
                Some("auth_ok") => vec![Step::Failed(Fail::Protocol("host failed mutual authentication"))],
                Some("auth_fail") => vec![Step::Failed(Fail::Refused(m.s("reason").unwrap_or("").into()))],
                _ => vec![Step::Failed(Fail::Protocol("unexpected message during auth"))],
            },
            ClientState::WaitPair { peer, shared, key } => match m.t() {
                Some("pair_ok") if mac_of(m, "proof").is_some_and(|p| hs::mac_equals(&p, &hs::pair_ack_proof(&key, &shared.t))) => {
                    vec![Step::Ready(Box::new(Ready { channel: shared.channel(false), peer, new_key: Some(key) }))]
                }
                Some("pair_ok") => vec![Step::Failed(Fail::Protocol("host failed mutual authentication"))],
                Some("pair_fail") | Some("auth_fail") => vec![Step::Failed(Fail::Refused(m.s("reason").unwrap_or("").into()))],
                Some("bye") => vec![Step::Failed(Fail::Refused("cancelled".into()))],
                _ => vec![Step::Failed(Fail::Protocol("unexpected message during pairing"))],
            },
            ClientState::ConfirmUser { peer, shared } => match m.t() {
                // The host's user rejected or closed before ours answered.
                Some("pair_fail") => vec![Step::Failed(Fail::Refused(m.s("reason").unwrap_or("").into()))],
                Some("bye") => vec![Step::Failed(Fail::Refused("cancelled".into()))],
                _ => {
                    self.state = ClientState::ConfirmUser { peer, shared };
                    vec![]
                }
            },
            ClientState::Start | ClientState::Done => vec![Step::Failed(Fail::Protocol("unexpected message"))],
        }
    }

    /// Our user confirmed (or not) that the digits match.
    pub fn decide(&mut self, accept: bool) -> Vec<Step> {
        let ClientState::ConfirmUser { peer, shared } = std::mem::replace(&mut self.state, ClientState::Done) else { return vec![] };
        if !accept {
            return vec![
                Step::Send(msg("bye").str("reason", "user").build()),
                Step::Failed(Fail::Refused("rejected".into())),
            ];
        }
        let k = shared.confirm_key();
        let pair = msg("pair").str("mode", "confirm").str("proof", B64.encode(hs::pair_proof(&k, &shared.t))).build();
        self.state = ClientState::WaitPair { peer, shared, key: k };
        vec![Step::Send(pair)]
    }
}
