# AirBridge for Linux

Rust, one workspace, one crate per concern. UI in Slint. Built to run on any distribution without per-distro setup:
screen sharing and remote input go through the desktop portals (PipeWire), the clipboard works on Wayland and X11,
notifications and the tray use the freedesktop D-Bus standards, and releases ship as an AppImage and a Flatpak.

| Crate | What it holds |
|---|---|
| `crates/protocol` | The wire format from `docs/protocol.md`: constants, binary frames, file names, pairing links. No I/O. |
| `crates/crypto` | The handshake math (pairing keys, digits, MACs, session keys) and the encrypted channel (§3). |
| `crates/session` | The handshake itself (hello, QR and confirm pairing, auth) as a pure state machine. |
| `crates/net` | Sockets and files: the WebSocket host (ports 47632–47641, `/v2`), the encrypted session with pings, mDNS, paired devices in `~/.config/airbridge` (0600). |
| `crates/features` | What each feature decides, pure and tested: clipboard sync (new copies, echo suppression, limits), being controlled (the lease, edges, held keys), HID to Linux key codes, sharing the screen (request, sizes, frames, flow control). |
| `crates/media` | Screen pictures for sharing: scaling (BGRX to RGB, averaged) and H.264 encoding with OpenH264 built in, so no codec setup on any distribution. |
| `crates/platform` | This desktop's services behind small types: the clipboard (Wayland data-control, X11), start at login (freedesktop autostart), the firewall (firewalld or ufw through polkit), input injection (XTest on X11, the RemoteDesktop portal on Wayland), screen capture (X11, and the ScreenCast portal with PipeWire on Wayland). |
| `crates/app` | The program: the service (`src/service.rs`), what the window shows as tested plain data (`src/state.rs`), the Slint windows (`ui/`: the shared glass theme, the main window, the first-run guide; `src/ui`), the guide as tested plain data (`src/setup.rs`). `airbridge --headless` runs without a window. |

Tests: `cargo test` in this folder. Each crate has unit tests next to its code and cross-platform checks in `tests/`
(the handshake is checked byte for byte against `docs/test-vectors/handshake.json`, made by the Windows app).

Verified with the real Mac app: it pairs with `airbridge --headless` through the link, reconnects with the stored key,
and the clipboard syncs both ways; the Mac's Show Screen shows this screen (X11, 1920×1080, up to 60 fps) live and
clicks in it land here. Wayland screen sharing is built (ScreenCast portal + PipeWire) and reaches the portal, but
hasn't streamed frames on a real Wayland desktop yet. Next: files, notifications, the tray, then the AppImage and
Flatpak.
