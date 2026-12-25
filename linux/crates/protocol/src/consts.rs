//! Fixed values from docs/protocol.md.

/// §2.2: hosts listen on the first free port of 47632 … 47641.
pub const PORT_FIRST: u16 = 47632;
pub const PORT_COUNT: u16 = 10;
/// §2.2: the only WebSocket path a host accepts.
pub const WS_PATH: &str = "/v2";
/// §3.1: `hello.v`.
pub const VERSION: u64 = 2;
/// §2.3: mDNS service type.
pub const SERVICE_TYPE: &str = "_airbridge._tcp.local.";
/// §2.1: `plat` for this app.
pub const PLATFORM: &str = "linux";

/// §3: the handshake must finish in this long (60 s once `pair_start` arrived).
pub const HANDSHAKE_TIMEOUT_SECS: u64 = 10;
pub const PAIR_TIMEOUT_SECS: u64 = 60;
/// §4: ping after this much silence on our side, give up after this much silence from the peer.
pub const PING_AFTER_SECS: u64 = 5;
pub const DEAD_AFTER_SECS: u64 = 15;

/// §5: clipboard text limit; §9: frame limits.
pub const MAX_CLIP_TEXT: usize = 512 * 1024;
pub const MAX_TEXT_FRAME: usize = 1024 * 1024;
pub const MAX_CHUNK_PAYLOAD: usize = 1024 * 1024;
/// §6.4: what we send per chunk and offer as a window.
pub const CHUNK_SIZE: usize = 512 * 1024;
pub const DEFAULT_WINDOW: u64 = 8 * 1024 * 1024;
pub const ACK_EVERY: u64 = 1024 * 1024;

/// §3.1 capability names this crate's users may advertise.
pub mod caps {
    pub const CLIP: &str = "clip";
    pub const CLIP_MEDIA: &str = "clip_media";
    pub const XFER: &str = "xfer";
    pub const CTL_SOURCE: &str = "ctl_source";
    pub const CTL_TARGET: &str = "ctl_target";
    pub const MIRROR_SOURCE: &str = "mirror_source";
    pub const MIRROR_SINK: &str = "mirror_sink";
    /// A mirror sink that shows the source's cursor shape with its own pointer (`mirror_cursor` messages, §8.7).
    pub const MIRROR_CURSOR: &str = "mirror_cursor";
    pub const NOTIF_SINK: &str = "notif_sink";
    pub const NOTIF_SOURCE: &str = "notif_source";
    pub const CALL_SINK: &str = "call_sink";
    pub const CALL_RING: &str = "call_ring";
    pub const CALL_RING_PICK: &str = "call_ring_pick";
    pub const BATTERY_SINK: &str = "battery_sink";
    pub const SCREENTIME_SINK: &str = "screentime_sink";
    pub const SCREENTIME_SOURCE: &str = "screentime_source";
    pub const UNLOCK_SOURCE: &str = "unlock_source";
    pub const UNLOCK_TARGET: &str = "unlock_target";
}
