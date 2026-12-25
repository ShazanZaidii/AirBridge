//! What each feature decides, with no desktop and no sockets: the app feeds in what happened and does what comes out.
//!
//! - [`airweb`]: AirWeb's rules (docs/airweb.md): request heads, tokens, the pool's signature, the short link, zip names.
//! - [`call`]: a phone's calls here (§13.3): the state, who's calling, answer / decline / end / mute / speaker.
//! - [`chords`]: shortcuts that keep their meaning on another system (Ctrl+C is ⌘C on a Mac).
//! - [`clip`]: clipboard sync (§5): what to send, what to set, and never echoing a copy back.
//! - [`control`]: being controlled (§8): the lease, entering and leaving through an edge, what to inject.
//! - [`edge`]: controlling another device through a screen edge (§8 as `ctl_source`): the layout, the push, the hand-off.
//! - [`keys`]: HID usage IDs to Linux key codes.
//! - [`notif`]: a phone's notifications here (§13): the list in the phone's order, banners, replies; a device's battery (§14).
//! - [`scrcpy`]: Pro mirroring (§8.9): the scrcpy wire format, adb's answers, the window's input as phone touches.
//! - [`screentime`]: screen time both ways (§15): this computer's own use, and every device's days to show.
//! - [`mirror`]: sharing this screen (§8.7): the request, sizes, frames, flow control.
//! - [`quality`]: how sharp and smooth a shown screen is (the viewer's Resolution and Frame rate).
//! - [`xfer`]: file transfer (§6): offers, chunks, the window and acks, safe file names.
//! - [`view`]: showing another device's screen here (§8.7 as sink): the request, frames, acks, what to show.

pub mod ancs;
pub mod airweb;
pub mod call;
pub mod chords;
pub mod clip;
pub mod desknotif;
pub mod control;
pub mod edge;
pub mod keys;
pub mod mirror;
pub mod notif;
pub mod quality;
pub mod ring;
pub mod screentime;
pub mod scrcpy;
pub mod unlock;
pub mod view;
pub mod widgets;
pub mod xfer;
