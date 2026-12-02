//! The AirBridge wire format (docs/protocol.md), with no I/O: what every Linux crate agrees on.
//!
//! - [`consts`]: ports, paths, mDNS, limits, capability names (§2, §9)
//! - [`frames`]: binary frame kinds and the file chunk frame (§6.2)
//! - [`names`]: received file names made safe (§6.3)
//! - [`link`]: the pairing QR / link (§2.4)
//! - [`message`]: building and reading JSON control messages (§1 design rules)

pub mod consts;
pub mod frames;
pub mod link;
pub mod message;
pub mod names;
