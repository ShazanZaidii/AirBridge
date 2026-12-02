# AirBridge for Linux

Rust, one workspace, one crate per concern. UI in Slint. Built to run on any distribution without per-distro setup:
screen sharing and remote input go through the desktop portals (PipeWire), the clipboard works on Wayland and X11,
notifications and the tray use the freedesktop D-Bus standards, and releases ship as an AppImage and a Flatpak.

| Crate | What it holds |
|---|---|
| `crates/airbridge-protocol` | The wire format from `docs/protocol.md`: constants, binary frames, file names, pairing links. No I/O. |
| `crates/airbridge-crypto` | The handshake (pairing, auth, session keys) and the encrypted channel (§3). |

Tests: `cargo test` in this folder. Each crate has unit tests next to its code and cross-platform checks in `tests/`
(the handshake is checked byte for byte against `docs/test-vectors/handshake.json`, made by the Windows app).

Work in progress: the network layer, the platform integrations and the app come next.
