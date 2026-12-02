//! The AirBridge handshake and encrypted channel (docs/protocol.md §3).
//!
//! - [`handshake`]: ephemeral P-256 keys, the transcript, pairing keys (QR and confirm), the 6 confirm digits,
//!   auth/pair MACs and the session keys.
//! - [`channel`]: the AES-256-GCM envelope every message travels in after `ready`.
//!
//! Checked against the shared vectors in docs/test-vectors/handshake.json (made by the Windows app).

pub mod channel;
pub mod handshake;
