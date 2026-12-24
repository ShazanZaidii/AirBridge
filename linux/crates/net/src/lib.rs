//! Networking for the Linux app: the parts that touch sockets and files.
//!
//! - [`store`]: this device's identity and the paired devices (`~/.config/airbridge`, private to the user)
//! - [`host`]: the WebSocket host (§2.2) running the handshake and then the encrypted session (§3.6, §4)
//! - [`mdns`]: advertising `_airbridge._tcp` (§2.3)
//!
//! Sessions hand every decrypted message to the app as an [`host::Event`]; the app answers through [`host::Sessions`].

pub mod host;
pub mod iface;
pub mod mdns;
pub mod store;
