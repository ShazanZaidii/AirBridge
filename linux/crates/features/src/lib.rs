//! What each feature decides, with no desktop and no sockets: the app feeds in what happened and does what comes out.
//!
//! - [`clip`]: clipboard sync (§5): what to send, what to set, and never echoing a copy back.

pub mod clip;
