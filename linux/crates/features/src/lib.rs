//! What each feature decides, with no desktop and no sockets: the app feeds in what happened and does what comes out.
//!
//! - [`clip`]: clipboard sync (§5): what to send, what to set, and never echoing a copy back.
//! - [`control`]: being controlled (§8): the lease, entering and leaving through an edge, what to inject.
//! - [`keys`]: HID usage IDs to Linux key codes.
//! - [`mirror`]: sharing this screen (§8.7): the request, sizes, frames, flow control.

pub mod clip;
pub mod control;
pub mod keys;
pub mod mirror;
