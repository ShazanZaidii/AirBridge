//! The desktop services AirBridge uses, behind small types so the rest of the app never touches a toolkit or a
//! display server directly. Each works the same on any distribution: the standards (Wayland protocols, X11,
//! freedesktop D-Bus, xdg-desktop-portal), never a distro-specific tool.
//!
//! - [`clipboard`]: read and write text on Wayland (data-control) and X11, polled for changes
//! - [`activity`]: the app in front and the idle time, for this computer's screen time (X11)
//! - [`autostart`]: start at login (freedesktop autostart)
//! - [`firewall`]: open AirBridge's ports in firewalld or ufw through polkit
//! - [`capture`]: grabbing the screen for sharing (X11, and the ScreenCast portal with PipeWire on Wayland)
//! - [`desktop`]: what the shortcut buttons mean on GNOME, KDE, Xfce, Cinnamon and MATE
//! - [`notify`]: desktop notifications with buttons and a reply field, and what the user did with them
//! - [`input`]: injecting pointer and keyboard input (XTest on X11, the RemoteDesktop portal on Wayland)
//! - [`pointer`]: this computer's own mouse and keyboard for controlling another device through a screen edge (X11,
//!   and the InputCapture portal with libei on Wayland); [`edges`]: the edge geometry both use

pub mod activity;
pub mod autostart;
pub mod capture;
pub mod desktop;
pub mod launcher;
pub mod window;
#[cfg(target_os = "linux")]
pub mod wayland_keys;
#[cfg(target_os = "linux")]
pub mod wayland_activity;
#[cfg(target_os = "linux")]
pub mod notify_watch;
#[cfg(target_os = "linux")]
pub mod previewer;
pub mod clipboard;
pub mod files;
pub mod firewall;
pub mod fprint;
pub mod input;
pub mod pointer;
pub mod xdnd;
pub mod edges;
pub mod glow;
pub mod notify;
pub mod power;
pub mod btcall;
#[cfg(target_os = "linux")]
pub mod iphone;
#[cfg(target_os = "linux")]
mod capture_portal;
#[cfg(target_os = "linux")]
pub mod screencast;
