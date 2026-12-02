//! The session handshake (docs/protocol.md §3) with no sockets: feed it the peer's messages, carry out the steps it
//! returns (send this, show these digits, the session is ready). The network crate drives it over WebSocket; the
//! tests drive a client and a host against each other in memory.

mod handshake;

pub use handshake::{Client, ClientPairing, Fail, Host, HostPairing, Identity, PeerInfo, Ready, Step};
