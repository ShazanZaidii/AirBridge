# AirBridge for Linux

Rust, one workspace, one crate per concern. UI in Slint, in the same grayscale frosted glass as the Mac and Windows
apps. Built to run on any distribution without per-distro setup: screen sharing and remote input go through the
desktop portals (PipeWire) on Wayland and X11 directly, the clipboard works on both, notifications and the tray use the
freedesktop D-Bus standards.

What it does, like the Mac and Windows apps:

- **Clipboard** both ways: text, pictures and files, with filters (copied text that starts with, contains or ends with
  something stays here).
- **Files** both ways, the drop dock (start dragging files and AirBridge comes out to drop them on; X11) and dragging
  files across a screen edge onto another computer (X11); **AirWeb** for phones and computers without AirBridge.
- **One keyboard and mouse**: push the pointer through a screen edge onto your phone or another computer (X11, and the
  InputCapture portal on GNOME 45+ / KDE Plasma 6.1+), with the edge glow and display arrangement; be controlled from
  them; keyboard capture.
- **Screens**: see and control your phone or another computer in a window, share this screen with them; **Pro
  mirroring** of a phone set up once over Wireless debugging (adb and the bundled scrcpy server).
- **Phone notifications and calls**: desktop banners with their buttons and replies, the panel's list, the call card,
  where a call rings (Smart, Always, Never; one computer rings).
- **This computer's notifications** on your other computers (freedesktop and GNOME notifications, read on the session
  bus), **its battery** in their battery lists.
- **Screen time** of every device, this computer's own included (X11; on Wayland the wlr foreign-toplevel protocol or
  a KWin script for the app in front, ext-idle-notify or GNOME for idle time).
- **Desktop widgets**: Batteries and Screen Time on the desktop, under your windows.
- A first-run guide, Settings like the Mac's, the tray.

Not possible on Wayland: the drop dock and carrying a drag across an edge (Wayland tells no app a drag started), the
edge glow on GNOME (no layer shell), the apps in GNOME's screen time (GNOME tells no app which window is in front).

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

Tested in an Ubuntu 24.04 VM against the real Mac app (pairing, clipboard, files, screen sharing, edge crossing, screen
time, notifications both ways, the widgets) and under headless Sway for Wayland; not yet on real GNOME or KDE hardware
or with a phone. `airbridge --headless` runs without a window.

Packages: `packaging/appimage.sh` builds `AirBridge-Linux-<arch>.AppImage` (x86_64 on Ubuntu 22.04 so it runs on
glibc 2.35 and newer; aarch64 the same way on ARM). On GNOME, AirBridge installs its own small Shell extension
(`crates/platform/assets/gnome-extension`) the first time it runs; it starts working after the next login and gives
per-app screen time and the drop dock there.
