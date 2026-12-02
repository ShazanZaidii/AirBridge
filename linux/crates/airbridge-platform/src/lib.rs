//! The desktop services AirBridge uses, behind small types so the rest of the app never touches a toolkit or a
//! display server directly. Each works the same on any distribution: the standards (Wayland protocols, X11,
//! freedesktop D-Bus, xdg-desktop-portal), never a distro-specific tool.
//!
//! - [`clipboard`]: read and write text on Wayland (data-control) and X11, polled for changes

pub mod clipboard;
