# AirBridge Protocol v2

Status: **normative** for all AirBridge implementations (Android, macOS, Windows, and future Linux/iOS).
Every implementation must follow this document exactly. Where a platform cannot do something, it must
degrade gracefully (ignore the message, or omit the capability from `caps`), never invent a new message.

v2 is **not** backward compatible with the old colon-delimited v1 protocol. All apps are updated together.

---

## 1. Overview

```
 ┌────────────┐   WebSocket (ws://host:port/v2)   ┌────────────┐
 │  Client    │ ─────────────────────────────────▶ │   Host     │
 │ (Android,  │   JSON text frames  = control      │ (macOS,    │
 │  Windows   │   binary frames     = file chunks  │  Windows)  │
 │  as client)│ ◀───────────────────────────────── │            │
 └────────────┘                                    └────────────┘
```

- **Host** = a device that runs a WebSocket server and advertises itself over mDNS. Desktops (macOS, Windows,
  Linux) are hosts.
- **Client** = a device that dials a host. Phones (Android, iOS) are clients only. Windows is *also* a client
  when it connects to a Mac. macOS may dial out to another host from its menu.
- A **session** is one authenticated WebSocket connection between two devices. A device may have many
  sessions at once (multi-device). All messages below are symmetric unless stated: either side may send them.
- The protocol is **transport-agnostic** (see §10). WebSocket is the LAN transport. Android↔Android uses
  Nearby Connections carrying the same messages.

### Design rules

1. Every text frame is **one JSON object** with a string field `"t"` (type). Unknown `t` → ignore.
2. Every binary frame starts with **one kind byte** (§6). Unknown kind → ignore.
3. **Clipboard text is never confused with commands**: it only ever travels inside `{"t":"clip"}`.
4. State is **per session**. Two peers sending files at the same time must not interfere.
5. **No authentication, no commands.** Nothing but `hello`/`auth`/`pair*` is accepted before a session is
   `ready`, and **everything after `ready` is encrypted** (§3.6). A plaintext frame after `ready` is a
   protocol error → close.
6. Key codes are **USB HID usage IDs** (page 0x07) - never platform virtual-key codes (§8.4).
7. Numbers may be floats where noted. Text is UTF-8. Base64 is standard (RFC 4648, with padding).

---

## 2. Identity, discovery, and addressing

### 2.1 Device identity

| Field      | Value |
|------------|-------|
| `id`       | UUID v4, lowercase, generated on first run, persisted forever (survives renames and IP changes). |
| `name`     | User-visible name. Default: computer name / `Build.MODEL`. May change. |
| `plat`     | `android` · `macos` · `windows` · `linux` · `ios` |
| `form`     | Optional, `tv` on Android TV (§3.1). |
| `app`      | App version string, e.g. `"2.0.0"`. Informational. |

Peers are always remembered and looked up **by `id`**, never by IP or port.

### 2.2 Port

Hosts listen on TCP **47632**. If busy, try 47633 … 47641 in order. The port actually bound is advertised
over mDNS and encoded in the pairing QR. Clients must never assume the port.

WebSocket path: **`/v2`**. A host must reject any other path (HTTP 404) so v1 clients fail fast.

**Phones host too.** Android also listens and advertises (§2.3) while AirBridge runs, so two phones on
the same network pair over Wi-Fi without Bluetooth (Nearby, §10, remains the route when there is no
shared network). The phone that dials is the client; the hosting phone accepts pairing only after its
user confirmed the same 6 digits (§3.3 `confirm`), stores the peer as incoming-only and never dials it,
so two phones never race to connect to each other. A host that cannot be discovered (networks that block
multicast, an emulator behind NAT) can still be paired by entering its address on the other device.

### 2.3 mDNS / Bonjour

Service type **`_airbridge._tcp`**, domain `local.`. Instance name = the device `name` (the OS may append
` (2)` on collision - that is fine, clients use the TXT record).

TXT record (all keys required, except `form`):

| Key    | Value |
|--------|-------|
| `v`    | `2` |
| `id`   | device id |
| `name` | device name |
| `plat` | platform |
| `form` | optional: `tv` on Android TV (§3.1); absent otherwise |

Clients browse continuously while the app is running and resolve `id → (ip, port)` from TXT + SRV/A records.
A paired peer is reconnected to **whatever address mDNS currently reports for its `id`**; the last known
address is only a fallback when mDNS has nothing. IPv6 link-local addresses must be bracketed in URLs or
avoided; prefer IPv4 when both are present.

### 2.4 Pairing QR / link

Hosts display a QR encoding:

```
airbridge://pair?v=2&id=<hostId>&name=<urlencoded name>&plat=<plat>&addr=<ip>&port=<port>&k=<base64url secret>
```

- `k` is 32 random bytes, base64url without padding. It is the **pairing secret** (§3.3). A secret lives at
  most 10 minutes; the host also rotates it the next time the QR is shown after a successful pairing.
- `addr`/`port` are hints; the client still prefers the mDNS address for `id` if available.

When the client cannot scan (e.g. Windows pairing with a Mac, or a phone that picked the host from the
discovery list), pairing uses **numeric comparison** (§3.3, mode `confirm`): both devices display the same
6 digits derived from the key exchange and both users confirm. Nothing is typed, and a sniffer cannot
brute-force anything offline.

---

## 3. Session handshake

Timeline for every new WebSocket connection. The handshake must complete within **10 seconds** or the host
closes the socket.

```
Client                                   Host
  │── hello ───────────────────────────────▶│
  │◀────────────────────────────── hello ───│   (host says whether it already knows this client)
  │                                         │
  │  paired:                                │
  │── auth ────────────────────────────────▶│
  │◀──────────────────── auth_ok | auth_fail│
  │                                         │
  │  not paired:                            │
  │── pair ────────────────────────────────▶│
  │◀──────────────────── pair_ok | pair_fail│
  │                                         │
  │            session is READY             │
```

### 3.1 `hello` (both directions)

```json
{"t":"hello","v":2,"id":"<uuid>","name":"Shazan's Mac","plat":"macos","app":"2.0.0",
 "caps":["clip","xfer","ctl_source","ctl_target","trackpad"],
 "nonce":"<base64 16 random bytes>",
 "pk":"<base64 65-byte uncompressed P-256 public key>",
 "screen":{"w":1080,"h":2400},
 "paired":true,
 "hw":"<32 hex chars>",
 "form":"tv"}
```

- `form` (optional) - what kind of device it is beyond `plat`, only for how peers show it: `"tv"` for Android TV / Google TV.
  Absent means the usual device of that platform (a phone or tablet for `android`). `plat` stays `android` on a TV, and
  everything a peer does with an `android` device (capabilities, control, mirroring) is unchanged; peers that don't know
  `form`, or a value of it, ignore it. Also sent as the mDNS TXT key `form` (§2.3), so discovery lists can show it.

- `hw` (optional) - a fingerprint of the physical device that survives reinstalling the app: a hash of the hardware id
  (Android: the Widevine device id, which Android keeps per app name and not per signing key, so debug, GitHub and store
  builds on one phone are one phone; else `ANDROID_ID`. Mac: the platform UUID; Windows: the machine GUID; Linux: the
  machine id; iPhone: a random secret kept in the Keychain), never the id itself. `id` is new
  on every install, so a device that remembers peers by `id` alone keeps one dead entry per reinstall. A peer that stores
  `hw` with a pairing can recognise "the same device under a new `id`" (same `hw`, different `id`) and replace the old
  entry; two devices that merely share a name have different `hw` values and are both kept. Never replace an entry that is
  connected, and never match without an `hw`: entries paired before `hw` existed are offered to the user for removal, not
  removed.

- `hw_also` (optional) - up to 4 older fingerprints of the same device (Android: the `ANDROID_ID` hash it sent before).
  An entry stored with any of them is an earlier install too, and is replaced like one with `hw`. The stored fingerprint
  of the entry that just connected becomes `hw`.

- `v` must be `2`. Otherwise reply `{"t":"auth_fail","reason":"version"}` and close.
- `caps` (capabilities) - subset of:
  - `clip` – sends/accepts clipboard
  - `clip_media` – can put a received clipboard image or file list on its clipboard (§5.1)
  - `xfer` – sends/accepts file transfers
  - `ctl_source` – can control others (has a physical pointer that can leave the screen)
  - `ctl_target` – can be controlled (shows a virtual cursor, injects input)
  - `type_target` – can type text into the focused field (`key` messages with `text`, editing keys and
    copy/cut/paste/select-all shortcuts reach a text field). Only ever sent together with `ctl_target`. Android
    advertises it only while its optional "AirBridge Typing & Clipboard" accessibility service runs; without it a
    `ctl_target` phone still takes pointer input, actions, Esc/arrows/Page Up/Down, but drops text and editing
    keys. Controllers may use it for UI hints only; they must keep sending `key` as usual and ignore caps they
    don't know.
  - `trackpad` – can act as a direct input device (phone trackpad/keyboard mode)
  - `mirror_source` – can stream its screen (§8.7). Android phones advertise it on API ≥ 29 with a hardware
    H.264 encoder; the phone's user still allows every session (§8.7 "Phone as source")
  - `mirror_sink` – can display a streamed screen and send absolute input (§8.7). Phones, and Macs (mirror window
    for a phone); Windows only once its decoder exists
  - `drag_files` – as a **target**, understands `drag_carry` / `drag_drop` / `drag_cancel` (§8.8): shows a drag
    ghost next to its cursor and accepts the files that follow. Meaningful only together with `ctl_target` and
    `xfer` (controllers only ever carry to a `ctl_target` peer they captured).
  - `notif_source` / `notif_sink` – forwards its notifications / shows a phone's notifications and sends back
    dismiss, reply and actions (§13). `call_source` / `call_sink` – the same for phone calls (§13.3). Android
    advertises both `_source` caps (the user still turns each feature on; `notif_state` says whether it is on);
    macOS and Windows advertise both `_sink` caps.
  - `call_audio` / `call_audio_info` – a computer that carries call audio as the phone's Bluetooth hands-free unit
    / a phone that reports its Bluetooth facts for that (§13.4). Android advertises `call_audio_info`; Windows (with
    package identity) and Linux (with PipeWire) advertise `call_audio`; macOS refuses the voice link to third-party apps.
  - `adb_wifi` – Android 11+ phone that answers `adb_wifi` (§8.9): reports and opens Wireless debugging for a
    computer's Pro mirroring.
- `nonce` – fresh per connection, used in auth/pair MACs.
- `pk` – a fresh **ephemeral** NIST P-256 (secp256r1) public key, X9.63 uncompressed (`0x04‖X‖Y`, 65 bytes),
  generated per connection and never reused. It feeds the session keys (§3.6). Reject a `hello` without a
  valid point.
- `screen` – optional, pixel size of the primary display.
- `paired` – **host only**: `true` if the host has a stored key for the client's `id`.

The client sends `hello` first. The host replies with its own `hello`.

### 3.2 `auth` / `auth_ok` / `auth_fail` (already paired)

Let `K` be the stored 32-byte shared key for this peer (§3.3). `cNonce`/`hNonce` are the raw bytes from the
two `hello` messages, `cPk`/`hPk` the raw 65-byte public keys. `HMAC` = HMAC-SHA256. `|` = byte
concatenation of the UTF-8 strings/bytes shown. Define the **transcript**:

```
T = cNonce | "|" | hNonce | "|" | clientId | "|" | hostId | "|" | cPk | "|" | hPk
```

```json
C→H  {"t":"auth","mac":"<base64 HMAC(K, "auth|" | T)>"}
H→C  {"t":"auth_ok","mac":"<base64 HMAC(K, "auth_ack|" | T)>"}
H→C  {"t":"auth_fail","reason":"unpaired|bad_mac|version|busy"}
```

Because `T` contains both ephemeral public keys, a MITM that substitutes keys fails authentication.

The client **must verify** `auth_ok.mac` (mutual authentication) and close if it is wrong.
On `auth_fail` with `unpaired` or `bad_mac`, the client forgets its stored key for that host and shows
"Pair again". The host closes the socket after sending any `auth_fail` or `pair_fail`.

### 3.3 `pair_start` / `pair` / `pair_ok` / `pair_fail` (first contact)

Both sides first compute the ECDH shared secret `Z` = x-coordinate of ECDH(own ephemeral private key,
peer `pk`) (32 bytes). There are two pairing modes:

| Mode | How the long-term key `K` is derived | User action |
|------|--------------------------------------|-------------|
| `qr` | `K = HMAC-SHA256(key = S, data = "airbridge/v2/pair|" \| clientId \| "|" \| hostId)` where `S` = the 32 raw bytes from the QR's `k` | scanning the QR is consent; no prompt on the host |
| `confirm` | `K = HKDF-SHA256(ikm = Z, salt = cNonce \| hNonce, info = "airbridge/v2/pairkey|" \| clientId \| "|" \| hostId, 32 bytes)` | both devices show the same 6 digits; both users confirm |

The confirmation digits for mode `confirm`:

```
confirm = decimal( first 4 bytes of HMAC-SHA256(key = Z, data = "airbridge/v2/confirm|" | T) as u32 big-endian ) mod 1_000_000, zero-padded to 6 digits
```

An active MITM yields different `Z` on the two sides, hence different digits, which the users notice. A passive
sniffer learns nothing. No code is ever typed.

```json
C→H  {"t":"pair_start","mode":"confirm"}                 // host now shows "<client name> wants to pair · 483920 · Accept / Reject"
C→H  {"t":"pair","mode":"qr|confirm","proof":"<base64 HMAC(K, "pair|" | T)>"}     // confirm: sent after the client's user tapped Confirm
H→C  {"t":"pair_ok","proof":"<base64 HMAC(K, "pair_ack|" | T)>"}                  // confirm: sent after the host's user tapped Accept and the proof verified
H→C  {"t":"pair_fail","reason":"bad_proof|rejected|locked|not_pairing|timeout"}
```

Rules:
- `pair_start` is only needed for `confirm` (it lets the host show the digits early); a `pair {mode:"confirm"}`
  without it counts as an implicit start. A `pair` without `mode` means `qr`. `pair_start` replaces the 10 s
  handshake timeout with **60 s** on both sides (`timeout`). A client that cancels simply closes the socket.
- A `hello` without a valid on-curve `pk` is closed without reply (hosts may send `auth_fail` with reason
  `bad_hello` first).
- On success both sides persist `K` under the peer's `id` (Keychain on macOS, DPAPI/`ProtectedData` on
  Windows, Keystore-wrapped app-private storage on Android) together with `name` and `plat`.
- Hosts may disable pairing entirely (`not_pairing`). After **5 failed** `pair` proofs in either mode the host
  refuses pairing (`locked`) for 60 s and rotates its QR secret. A host showing more than 3 simultaneous
  confirm prompts answers further ones with `locked`.
- The client must verify `pair_ok.proof`.
- Android↔Android over Nearby Connections: Nearby's own authenticated link already had its digits confirmed by
  both users, so both sides treat mode `confirm` as auto-accepted (no second prompt).

Pairing secrets never travel over the network; only HMACs do.

### 3.4 Duplicate sessions

If a `hello` arrives from an `id` that already has a ready session, the host finishes the handshake on the
new socket, then sends `{"t":"bye","reason":"replaced"}` on the old one and closes it. Clients do the same
for outbound connections. A side that received `bye replaced` must not dial that peer again until a network
change or an explicit user action; a device never dials a peer it already has a ready session with.

### 3.5 Unpairing

`{"t":"unpair"}` - the sender has deleted its key; the receiver deletes its key and closes. "Forget device"
in any UI sends this if connected, then deletes locally.

### 3.6 Secure channel (mandatory after `ready`)

Once `auth_ok`/`pair_ok` has been exchanged, both sides derive session keys with forward secrecy:

```
keys  = HKDF-SHA256(ikm = Z, salt = cNonce | hNonce, info = "airbridge/v2/session|" | T, length = 64)
k_c2h = keys[0..32)     // client → host
k_h2c = keys[32..64)    // host → client
```

(`Z`, `T` as in §3.2/§3.3. HKDF = RFC 5869 extract-then-expand; implement with HMAC-SHA256 where the
platform lacks it.) The ephemeral private keys are destroyed after derivation.

**Every** subsequent message, in both directions, is one WebSocket **binary** frame:

```
byte 0        : 0x02  (kind = encrypted envelope)
bytes 1..8    : u64 big-endian  seq   (per direction, starts at 0, strictly +1 per frame)
bytes 9..     : AES-256-GCM( key = direction key, nonce = 0x00000000 ‖ seq (12 bytes), aad = bytes 0..8,
                             plaintext = u8 innerKind | payload )   // ciphertext ‖ 16-byte tag
```

- `innerKind` 0 = a JSON text message (payload = UTF-8 JSON), 1 = a binary frame as defined elsewhere
  (payload starts with its own kind byte, e.g. `0x01` file chunk, `0x03` video frame).
- A receiver rejects a frame whose `seq` is not exactly the next expected value (replay/reorder) and closes.
- A plaintext text frame or an unencrypted `0x01`/`0x03` frame after `ready` → close with `bye error` (the
  `bye` itself travels inside the envelope). Unknown outer kinds other than those are ignored. The first
  encrypted frame may follow `auth_ok`/`pair_ok` immediately.
- WebSocket-level ping/pong frames stay unencrypted (they carry no data). `ping`/`pong` messages are encrypted
  like everything else.
- Over transports that already encrypt (Nearby Connections) the envelope is still applied; it is cheap.

Threat model after this section: a LAN sniffer sees only device ids/names/platform in `hello` and ciphertext.
An active attacker cannot pair (confirm digits mismatch) nor hijack an existing pairing (no `K`).

---

## 4. Liveness

- `{"t":"ping","ts":<unix ms>}` → the receiver replies `{"t":"pong","ts":<same>}` immediately.
- Every side sends `ping` after **5 s** of not having sent anything.
- Any received frame counts as liveness. If nothing is received for **15 s**, the side closes the socket and
  (for clients) reconnects.
- WebSocket-level pings may be used in addition, never instead.

### 4.1 Reconnect policy (clients)

- Reconnect with exponential backoff: 1 s, 2 s, 4 s … capped at 30 s (60 s on Android), reset on success.
- On any network change (interface up/down, new IP) → re-resolve via mDNS and retry immediately.
- Never keep more than one connection attempt per peer `id` in flight.
- Closing with `bye` reason `replaced` or an explicit user disconnect must **not** trigger reconnect.

---

## 5. Clipboard

```json
{"t":"clip","kind":"text","text":"...","ts":<unix ms>}
```

- `kind` is `text` for now (`image` reserved, will use binary kind `0x02`).
- Max 512 KiB of `text`. Larger content is not sent; the sender shows a local notice.
- Sender: on local clipboard change, if the content differs from the last content set *by* AirBridge, send
  `clip` to **all** ready sessions. Local filter rules (ignore starts-with/contains) apply before sending.
- Receiver: set the local clipboard, remember a hash of the text, and **do not** re-broadcast when the local
  clipboard monitor sees that same content (echo suppression).
- **No relaying.** What came from one device ends there: it is never passed on to another, not as text, a picture or files, and
  not in answer to `clip_request` either. Each device syncs only with the devices it is connected to itself. A receiver should mark
  what it puts on the clipboard (a private clipboard format) instead of relying on timing.
- Android: because Android 10+ only allows clipboard reads from the focused app, the Android app sends `clip`
  when the user triggers a push (tile, bubble, share) and **automatically** after a `copy` action requested by
  a controller (§8.5) and when the app comes to the foreground with changed content.
- Android automatic sync (setting "Send copies to my computers automatically", default on): while the service
  runs, a local copy (clipboard listener where the ROM delivers it in the background; on stock Android 10+ only
  via the optional "AirBridge Typing & Clipboard" accessibility service, from the system clipboard overlay or a
  "Copy"/"Cut" tap; without that service only the bubble / tile / share / foreground paths remain) is debounced (400 ms),
  then read by briefly taking focus (a 1×1 overlay window, else the invisible activity) and sent as `clip`.
  Never sent automatically: clips flagged `android.content.extra.IS_SENSITIVE`, clips from another device
  (`IS_REMOTE_DEVICE`), file lists, and AirBridge's own clips (label `AirBridge`, 2 s echo window, hash). If the
  focused read cannot happen, the bubble shows a dot ("not sent yet"); tapping it sends. Nothing runs while the
  service is not running.
- Android floating bubble: it exists only for manual pushes. It is **hidden** while the phone is under a control
  lease (§8.6) or while the trackpad/mirror screen is open (copies are automatic there), and comes back when
  that ends.

- `{"t":"clip_request"}` asks a computer for the text on its clipboard now. It answers with one `clip` to that peer,
  under the same filters as a copy, or with nothing when there is no text to send. The iPhone's AirBridge keyboard sends it when it
  opens, because iOS kept AirBridge from hearing the copy itself. Phones don't answer it.

### 5.1 Clipboard images and files (`clip_media`)

A device that advertises the cap `clip_media` can put a received clipboard image or file list on its own clipboard. A
device whose clipboard holds an image or files sends it as an ordinary §6 transfer with one extra field:

```json
{"t":"xfer_offer","id":7,"clip":true,"files":[{"i":0,"name":"clipboard.png","size":482113,"mime":"image/png"}],"total":482113}
```

- **Who gets it.** Only peers whose `hello.caps` contain `clip_media`. A peer without the cap would save the data as a
  normal download, so it must never be sent one.
- **What is sent.** If the clipboard holds files, send the files. Otherwise, if it holds text, send the text (§5). Otherwise,
  if it holds an image, send the image as one file, as PNG named `clipboard.png` when the sender can produce it (a phone
  sends the file it was given, with its own name and an `image/*` mime). Receivers accept any image type and convert it
  if their clipboard needs another. Text wins over an image because rich copies (a spreadsheet range, a web page) carry both.
- **Limits.** An image is at most 25 MiB. Files must be regular files (no folders), at most 20 of them and 100 MiB in
  total. Anything over a limit is not sent, and the sender shows a local notice.
- **Not sent.** Clips flagged as concealed, transient or sensitive, clips that came from another device, and whatever this
  device itself just put on its clipboard.
- **Receiver.** Accepts as in §6.1, but keeps the data in a private cache folder instead of the downloads folder, shows no
  "received file" notice, and after `xfer_complete` puts the content on the clipboard: one file with an `image/*` mime
  becomes an image on the clipboard, anything else becomes a file list. The receiver remembers what it set so that it does
  not send it back. Cached data may be deleted after a day.
- `clip: true` is ignored by peers that do not know it, which is why the cap exists: peers add it to `hello.caps` only
  when they implement this section.

---

## 6. File transfer

Streaming, chunked, with receiver-driven flow control. Never read a whole file into memory.

### 6.1 Control messages

```json
S→R {"t":"xfer_offer","id":7,"files":[{"i":0,"name":"IMG_0001.jpg","size":3145728,"mime":"image/jpeg"}],"total":3145728}
R→S {"t":"xfer_accept","id":7,"window":8388608}
R→S {"t":"xfer_reject","id":7,"reason":"busy|disk|user"}
R→S {"t":"xfer_ack","id":7,"received":1048576}
S→R {"t":"xfer_done","id":7}
R→S {"t":"xfer_complete","id":7,"ok":true,"saved":["IMG_0001.jpg"]}
any {"t":"xfer_cancel","id":7,"dir":"out","reason":"user|error|disconnect"}
```

- `id` is chosen by the sender, unique within the session (a counter is fine). Because both directions pick
  their own ids, `xfer_cancel` carries `dir` from the point of view of the device sending the cancel:
  `"out"` = "my outgoing transfer", `"in"` = "the transfer I am receiving".
- The receiver sends `xfer_complete` only after it has processed `xfer_done` and written every earlier chunk.
  If a file is still incomplete when `xfer_done` arrives, the receiver sends `xfer_cancel` with reason `error`
  (there is no `ok:false`).
- `files[].i` is the file index, 0-based, in send order. `size` in bytes (may be 0).
- Paired devices **auto-accept** by default. (A future "ask first" setting may `xfer_reject` with `user`.)
- `xfer_ack.received` is the cumulative number of payload bytes received across all files of the transfer.
  The receiver sends it at least every **1 MiB** and after the last byte of each file.
- **Files give way.** `xfer_offer.ack` (optional, bytes) asks for an ack at least that often; a receiver that does so answers with
  the step it uses in `xfer_accept.ack` (64 KiB to 1 MiB; without it: every MiB). Everything between two devices shares one
  connection, so a pointer move waits behind the file data sent before it. A sender therefore keeps less than `window` on the
  way: about 150 ms' worth normally, and while a pointer or keyboard is in use between any two devices it takes part in (the
  last 1.5 s) only what the shortest measured round trip needs plus 8 ms, in 64 KiB chunks. Measured: 608 ms of extra delay for
  a pointer move became 20 ms.
- `window` (bytes) is chosen by the receiver (default 8 MiB). The sender must never have more than `window`
  unacknowledged bytes in flight: `sentBytes - lastAckedReceived <= window`. This replaces all sleeps.
- `xfer_done` is sent after the last chunk; `xfer_complete` is sent once every file has been fully written
  and closed. `saved` contains the final file names actually used (after de-duplication).
- On `xfer_cancel` or session loss the receiver deletes partial files and clears state for that `id`.

### 6.2 Binary chunk frame

```
byte 0        : 0x01  (kind = file chunk)
bytes 1..4    : u32 big-endian  transfer id
bytes 5..8    : u32 big-endian  file index
bytes 9..16   : u64 big-endian  byte offset of this chunk within the file
bytes 17..    : payload (1 .. 1 MiB bytes; recommended 256–512 KiB)
```

- Chunks of one file are sent in increasing offset order; a receiver may still use the offset to write.
- A file is complete when `offset + payloadLength == size`. Zero-size files have no chunks.
- Chunks for unknown/cancelled `id` are ignored.

### 6.3 Saving

- Destination: `~/Downloads/AirBridge Transfers/` (macOS, Windows, Linux) or MediaStore `Download/AirBridge
  Transfers/` (Android).
- File name sanitisation (receiver, mandatory): take the last path component only; remove `\0`, `/`, `\`,
  control characters and `<>:"|?*`; strip leading dots and spaces and trailing dots and spaces; prefix
  Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`, with or without extension) with
  `_`; truncate to 200 bytes; if empty use `file`. If the name exists, append ` (2)`, ` (3)` … before the
  extension.
- After completion the receiver puts the received file URLs on the clipboard (where the platform supports
  file clipboards) and shows a notification.

### 6.4 Speed guidance

- 512 KiB chunks, no artificial delays, write to disk off the receive thread (bounded queue).
- Window: at least 8 MiB; a receiver writing to slow storage (a nearly full phone) should offer more (Android offers
  32 MiB), so a storage stall does not stop the sender at once. Senders accept up to 64 MiB.
- Disable Nagle on the TCP socket if the stack allows. Use WebSocket permessage-deflate = **off**.
- Let the TCP send buffer grow. On Wi-Fi the send buffer bounds the speed (buffer ÷ round trip); a 128 KiB buffer caps
  a 5 GHz link at about 10 MiB/s. Kernel sockets grow it automatically (macOS and Android up to 4 MiB); Apple's
  Network.framework connections did not, so the Mac app uses plain BSD sockets.

---

## 7. Device & state messages

```json
{"t":"bye","reason":"replaced|user|shutdown|error"}       // sent right before closing, best effort
{"t":"error","code":"string","msg":"human readable"}      // informational, never fatal by itself
{"t":"name","name":"New Name"}                            // sender renamed itself; receiver updates its record
{"t":"key_state","caps":true}                             // see §8.3
```

---

## 8. Remote control

Terms: the **controller** is the device whose physical pointer/keyboard is used; the **target** is the device
that renders a virtual cursor and injects the input. All messages are direction-agnostic: a phone in trackpad
mode is a controller sending to a Mac target, and a Mac moving its cursor off-screen is a controller sending
to a phone target. A device only has to honour messages matching its `caps`.

### 8.1 Entering / leaving a target

```json
controller→target {"t":"ctl_enter","edge":"left","rel":0.42}
target→controller {"t":"ctl_leave","edge":"left","rel":0.40}
controller→target {"t":"ctl_leave"}
```

- `edge` in `ctl_enter` is the edge **of the target screen** where the cursor appears. A controller that has
  the target arranged on its *right* sends `"edge":"left"`. `rel` ∈ [0,1] is the position along that edge
  (top→bottom for `left`/`right`, left→right for `top`/`bottom`).
- The target shows its virtual cursor at that point and starts applying `ptr_*`/`key` events.
- When the target's virtual cursor is pushed past the edge it entered through, the target sends `ctl_leave`
  with its own edge and `rel`; the controller resumes its local cursor at the matching point of its own edge.
  **This is the only required way back**; a controller may additionally offer a hotkey that sends
  `ctl_leave` (no edge) to recall the cursor.
- On `ctl_leave` in either direction, **both** sides release anything held: the target synthesises key-up for
  every pressed key, button-up for every pressed button; the controller resets its modifier tracking.
- **Acknowledgement (required).** A target answers `ctl_enter` with `{"t":"ctl_ack"}` as soon as its virtual cursor
  is shown and it can inject input. If it cannot (for example Android's accessibility service is off) it answers
  `{"t":"ctl_leave","reason":"unavailable"}` instead. A controller that has no `ctl_ack` within **1500 ms** of
  `ctl_enter` ends the capture itself: it puts its cursor back at the entry point, tells the user the device is not
  ready for remote control, and does not capture that peer again for a second (5 s after `unavailable`).
- **Escape is the controller's job.** A controller never depends on the target to give the cursor back. It also
  tracks the depth of the target's cursor from the deltas it sends and returns control when the user moves back
  through the entry edge, on `ctl_leave`, on the recall hotkey, and when the peer disappears. While captured it
  shows a visible hint how to return. On return the cursor reappears where the user's motion left it (the entry edge
  point plus the sideways travel), never at a stale earlier position.
- **Edge assignment is explicit.** A controller must not place a peer on an edge by itself except on a left or right
  edge with a middle span; top and bottom edges (menu bar, Dock) are never auto-assigned.
- A target controlled by one session that receives `ctl_enter` from another session accepts the new one and
  sends `ctl_leave` (with the old controller's entry edge and the current `rel`) to the old one.
- With several displays, `rel` is measured along the bounding box of **all** displays combined; a controller
  places an entering cursor on the outermost display at that coordinate.
- Trackpad/direct mode: a `trackpad` controller sends `ptr_*`/`key`/`action` **without** `ctl_enter`;
  targets accept them from any ready session.

Layouts (which peer sits on which edge, and the span of the edge) belong to each controller.
**Sharing an edge.** Any number of peers can share one edge; their spans never overlap. A peer that is put on an edge others are
on shares it with them in equal parts (two: half each), in the order along the edge. Making one longer or shorter moves the
border to the next one with it (none gets less than 10 %); moving one past the middle of another swaps the two; when one leaves,
its neighbour takes its part. A device never loses its place because of another. On a target, the part of the entry edge that
another device has leads to that device, the rest of it back where the pointer came from.

When the **user** places a computer that has the cap `ctl_pass`, it is told, so both arrangements agree:

```json
{"t":"ctl_side","edge":"top","start":0.25,"end":0.75}
```

`edge` is the edge of the **receiver** on which the sender now sits. The receiver places the sender there (same sharing rule). Without `start`/`end` (the sender has others on that edge too) a receiver that has it there already changes nothing
and sends nothing back. Nothing is sent for a device that was only switched off.

### 8.2 Pointer

```json
{"t":"ptr_move","dx":1.5,"dy":-2.0}             // relative, in controller pixels; target applies its own gain
{"t":"ptr_scroll","dx":0.0,"dy":-12.0,"px":true} // px=true: pixel deltas (trackpad); px=false: notch/line deltas
{"t":"ptr_btn","b":0,"down":true}               // b: 0 left, 1 right, 2 middle
{"t":"ptr_click","b":0,"n":2}                   // discrete click(s); n = click count (1 single, 2 double)
```

- `ptr_move`: positive `dy` moves down, positive `dx` moves right. Units are the controller's native pointer
  units (points on macOS, physical pixels on Windows and Android); the target applies its own gain.
- `ptr_scroll` values describe **content motion**: positive `dy` = content moves up, positive `dx` = content
  moves left. The controller converts its physical input using its own natural-scrolling preference; targets
  apply the values as-is and never invert again.
- `ptr_scroll.ph` (optional, with `px:true`): where the fingers are. `"move"` = on the trackpad, `"end"` = they just lifted
  (deltas may be 0), `"glide"` = the controller's own momentum afterwards. A phone scrolls with one continuous touch that goes
  down past its tap distance, follows the deltas and lifts on `end`, so it glides by itself and ignores `glide`. Without `ph`
  it lifts after 70 ms without news. A scroll must never reach the app as a tap.
- `ptr_btn`: `b:0` is the primary button. Down/up are always paired by the controller. Drags are button-down +
  moves + button-up; the target must support real-time drag (Android: `StrokeDescription` with `willContinue`).
- `ptr_click.n` is the click count **of this click** (like macOS `clickState`): a double tap arrives as `n:1`
  followed by `n:2` within the double-click interval. Targets inject one click per message and must not
  synthesise extra clicks.
- `{"t":"ptr_abs","x":0.52,"y":0.31}` - absolute position, normalised to the target's primary display (or the
  mirrored display in §8.7), 0..1. Used by mirror sinks and any absolute pointing device. Targets move the
  cursor there without gain.

#### Capture intent (controller behaviour)

Reaching a screen edge is not a request to cross. A controller captures the cursor only on a **deliberate
push-through**: the cursor is at an outer edge inside the peer's span **and** the user keeps pushing outward
so that the accumulated outward delta while pinned at the edge reaches **≥ 100 units within 500 ms**. Any
inward movement, a pause > 500 ms, a button held down, or leaving the span resets the accumulator. After a
return from a peer, that edge ignores pushes for 700 ms (no bounce). Implementations may add a "hold a
modifier to cross" or "corner-only" option, and should show a subtle edge indicator while the accumulator is
charging. Edges with no assigned or offline peer never capture.
- Controllers may coalesce moves to ≤ 120 messages/s.

### 8.3 Keyboard

```json
{"t":"key","hid":0x04,"down":true,"mods":1,"rep":false,"text":"A"}
{"t":"key","hid":0x2A,"down":true,"mods":0,"mirror":true}
```

`mirror:true` marks keys typed into a **mirror window** (§8.7) rather than through a shared cursor. The target then
treats the keyboard as the phone's own: no cursor-mode shortcuts (no solo ⌘/Ctrl taps, no Delete = recents, no
H/D holds, no Option+Tab = last app); Delete deletes, Tab tabs, Esc is Back. ⌘/Ctrl combinations (copy, paste,
select all) still apply. Without the flag the target applies its cursor-mode shortcuts, and only when it can tell
that nothing is being typed into (its text service is running and reports no focused editable field).

| Field  | Meaning |
|--------|---------|
| `hid`  | USB HID usage ID, page 0x07 (see §8.4). Modifier keys use their own IDs (0xE0–0xE7). |
| `down` | true = key down, false = key up. Every down must be followed by an up. |
| `mods` | bitmask of modifiers held **after** this event: 1 shift · 2 ctrl · 4 alt/option · 8 gui (cmd/win) · 16 caps-lock on (the controller's caps state) |
| `rep`  | auto-repeat (optional, default false). Controllers send repeats as further `down` events with `rep:true`; targets inject each one and never generate their own repeats. |
| `text` | the character(s) this key press produces with the current modifiers/layout, if printable (optional, only on `down`). Omitted while ctrl or gui is held, so shortcuts never type. Targets that cannot inject raw keys (Android accessibility) type `text` instead. |

- Controllers forward **every** key while controlling - they never hijack letters for special functions.
  Target-side semantics (e.g. Esc → Back on Android, Cmd/Win+H → Home) are decided by the **target**.
- Media/consumer keys (volume, brightness, play/pause…) are **not** sent as `key`; they are `action`s.
- `{"t":"key_state","caps":true|false}` is sent by any device whose physical caps-lock state changed, and on
  `ctl_enter`/when a trackpad session becomes ready. Receivers may show a Caps Lock indicator.

### 8.4 HID usage IDs (page 0x07) - reference

| Keys | HID |
|------|-----|
| A–Z | 0x04–0x1D |
| 1–9, 0 | 0x1E–0x27 |
| Enter, Esc, Backspace, Tab, Space | 0x28, 0x29, 0x2A, 0x2B, 0x2C |
| `-` `=` `[` `]` `\` | 0x2D, 0x2E, 0x2F, 0x30, 0x31 |
| `;` `'` `` ` `` `,` `.` `/` | 0x33, 0x34, 0x35, 0x36, 0x37, 0x38 |
| Caps Lock | 0x39 |
| F1–F12 | 0x3A–0x45 |
| PrintScreen, ScrollLock, Pause | 0x46, 0x47, 0x48 |
| Insert, Home, PageUp, Delete(fwd), End, PageDown | 0x49, 0x4A, 0x4B, 0x4C, 0x4D, 0x4E |
| Right, Left, Down, Up | 0x4F, 0x50, 0x51, 0x52 |
| Keypad `/ * - + Enter 1-9 0 .` | 0x54–0x63 |
| F13–F24 | 0x68–0x73 |
| LCtrl, LShift, LAlt, LGui, RCtrl, RShift, RAlt, RGui | 0xE0, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7 |

Platform mapping (each implementation owns a complete table):
- **macOS**: Carbon `kVK_*` virtual keycode ↔ HID (e.g. kVK_ANSI_A 0 ↔ 0x04, kVK_Return 36 ↔ 0x28,
  kVK_Delete 51 ↔ 0x2A, kVK_Command 55 ↔ 0xE3, kVK_RightCommand 54 ↔ 0xE7, kVK_Option 58 ↔ 0xE2,
  kVK_Control 59 ↔ 0xE0, kVK_Shift 56 ↔ 0xE1, kVK_LeftArrow 123 ↔ 0x50).
- **Windows**: use the hardware **scan code** (+ extended flag) from `KBDLLHOOKSTRUCT`, mapped with the
  standard PS/2 set-1 → HID table; for injection use `SendInput` with `KEYEVENTF_SCANCODE` (HID → set-1).
- **Android** (target): HID → `KeyEvent` keycode for navigation keys; printable keys use `text`.
- **Linux**: evdev keycodes map 1:1 through the kernel's HID table.
- **iOS**: `UIKey.keyCode` is already a HID usage.

### 8.5 Actions

```json
{"t":"action","name":"home"}
```

| name | Meaning (targets ignore what they can't do) |
|------|------|
| `home` `back` `recents` `last_app` `app_drawer` `notifications` `quick_settings` | Android navigation. `screenshot` sent to a phone takes a screenshot there: a Mac sends it for three fingers down on its trackpad while the cursor is on the phone (and `recents` for three fingers up), taking those swipes from Mission Control and App Exposé |
| `mission_control` `app_expose` `desktop_left` `desktop_right` `show_desktop` `spotlight` `lock` `keyboard_toggle` | macOS / desktop (`desktop_left` = switch to the desktop on the left, i.e. a swipe to the right on macOS; `show_desktop` = move windows aside to show the desktop). The phone sends these for **four- and five-finger** swipes alike, in Trackpad and Screen mode (up `mission_control`, down `app_expose`, right `desktop_left`, left `desktop_right`), and a four- or five-finger pinch together = `app_drawer` (Launchpad / the Apps view on macOS) / apart = `show_desktop`. Three-finger touches send nothing: Android skins take them for screenshots and split screen. Directions are as seen on the phone's screen in its current orientation |
| `dock_toggle` `menu_bar_toggle` `screenshot` | Screen-mode shortcuts. macOS: Dock hiding on/off (Cmd+Opt+D or the user's shortcut), menu bar auto-hide on/off (System Events, asks once for Automation permission), screenshot options (Cmd+Shift+5). Windows: `screenshot` = Win+Shift+S; the others do nothing. `notifications` opens Notification Center on macOS (the user's shortcut, else fn+N) and the notification panel on Windows |
| `zoom_in` `zoom_out` `look_up` | Touch gestures: a two-finger spread/pinch sends one `zoom_in`/`zoom_out` per step (macOS Cmd+`=`/Cmd+`-`, Windows Ctrl+`=`/Ctrl+`-`); a **firm press** (one still finger pressed clearly harder than the user's calibrated normal touch) sends `look_up` = force click (macOS Ctrl+Cmd+D), in Screen mode after a `ptr_abs` to the pressed point. Targets that don't know an action ignore it |
| `vol_up` `vol_down` `vol_mute` `brightness_up` `brightness_down` | hardware |
| `media_play_pause` `media_next` `media_prev` | media |
| `assistant` `dnd_toggle` | system |
| `swipe_up` `swipe_down` `swipe_left` `swipe_right` | gesture at the current cursor position |
| `copy` `paste` | clipboard action in the focused app. On Android, `copy` is followed by an automatic `clip` push (§5). |

### 8.6 Control arbitration - who controls whom

**Which device gets controlled** is decided on the controller: each outer edge of its screen layout has its
assigned peers, each with its own part of the edge (Display Arrangement), each peer sits on at most one edge, and the controller's UI always
shows the mapping ("Right edge → Pixel 9"). Pushing through a part of an edge controls exactly that peer. Trackpad and
mirror modes target the peer the user picked on the phone (a chooser appears when more than one desktop is
connected; the last choice is remembered and shown on screen).

**Any keyboard** (cap `kb_guest`, computers). When a pointer reaches a target **through** another computer (`ctl_enter.from`),
the keyboard on that computer types on the target too, so a hand can use one device's trackpad and the other one's keys. The
target tells it `{"t":"kb_here","on":true,"for":<holder id>}` when the pointer arrives and `{"t":"kb_here","on":false}` when it
leaves. Meanwhile that computer sends its own key presses as ordinary `key`/`action` messages with `"for":<holder id>` and keeps
them from itself; the target accepts them only from that computer and only while `for` holds the lease (anything else is
answered with `kb_here` off). They never take or renew the lease. Using that computer's own mouse gives its keyboard back; when
the holder's pointer moves again after 1.5 s of rest the target sends `on` once more. Esc three times ends it as well.

**Together.** Every paired device may point, click and type on a target at the same time: a phone's trackpad with a PC's keyboard, a
PC's mouse with the phone's keys. Held keys and buttons count together (Ctrl on one and a click on the other is a Ctrl-click) and
are released per device. The **control lease** only says whose pointer came in through an edge and can go out by one; a target
holds at most one:

| Event | Effect |
|-------|--------|
| `ctl_enter` from peer A | A takes the lease immediately (a person physically pushing a cursor always wins). If B held it via `ctl_enter`, B receives `ctl_leave` (entry edge + current `rel`); the target releases what B held. If B held an implicit (trackpad/mirror) lease, nothing is sent and B goes on alongside. |
| `ptr_*`/`key`/`action` from peer A while nobody holds a lease | A takes an **implicit** lease (trackpad/mirror use). It expires after **1500 ms** without input from anyone (60 s while A holds a key). |
| Input from peer B while A holds the lease | Applied; the lease stays with A. The first time B moves the pointer of an explicit holder, A receives `{"t":"ctl_ack","shared":true}`: its own reckoning of where the pointer is no longer holds, so only the target says when it leaves. |
| Input from a peer this device is driving itself | Dropped (no loops). It receives `{"t":"ctl_busy","holder":"<this device>"}` at most once per 2 s. |
| `ctl_leave` from the holder, holder disconnects, or implicit lease expires | Lease released; held keys/buttons released. |

**Passing on** (cap `ctl_pass`, both the controller and the target). A controlled device is not a dead end: its pointer
leaves through any edge that leads somewhere. The target decides which way, from what it knows:

1. The edge the pointer came in by leads back where it came from, after a light push (about 60 px within half a second), so
   reaching for something at that edge stays on the target.
2. Any other edge leads where the **target's own arrangement** says: to the controller, or to another connected device. These
   need the same deliberate push as §8.2 (with the same glow), no button held and no carried drag.
3. An edge with nobody on it is a wall. With a button held every edge is one: a drag (a selection, a window) never leaves.

```json
T→C {"t":"ctl_leave","edge":"left","home":true}                      back to the controller
T→C {"t":"ctl_leave","edge":"right","to":"<device id>","rel":0.4}     on to that device
C→T {"t":"ctl_enter","edge":"right","rel":0.4,"from":"<device id>"}   it came from there, not from the controller's screen
C→T {"t":"ctl_enter","edge":"right","rel":0.4,"again":true}           the device beyond couldn't be reached: stay
```

- `rel` with `to` is along the part of the edge that device has in the target's arrangement. With `home` it is sent only for the
  edge the pointer came in by.
- `across` (with `home`, for any other edge): the same along that edge. The controller then shows its cursor on the side of its own
  screen where it has the target, not where the cursor once went out, so devices can stand in a ring: computer 1, computer 2,
  phone, and on into computer 1 from its other side.

**A phone's sides** (cap `ctl_map`, phones). A phone has no arrangement to set up; each computer tells it where it sits:

```json
{"t":"ctl_map","edge":"right","start":0.0,"end":1.0}   // I'm past your right edge; start..end = the part of my edge you have
{"t":"ctl_map"}                                          // nowhere (not placed, or crossing there is off)
```

It is sent when a session becomes ready and after every change of the arrangement. With it the phone passes pointers on by the
three rules above; several computers on one of its edges share it in equal parts.
- On `to` the controller enters that device itself, over its own session with it, on the opposite edge, with `from` = the device
  it left. Its own cursor stays hidden throughout. If it has no session with that device it goes back in with `again`.
- A plain `ctl_leave` (a phone, an older app) from a device the pointer was passed on to means: back to the one before it.
- A target sends `to` only to a controller with `ctl_pass`. Esc three times always brings the pointer straight home.

**The last hand wins.** A device's own mouse always works, also while another device's pointer is on it. When it pushes through
an edge, the device first releases the lease (`ctl_leave` with `home`), then captures as usual. A `ctl_enter` from a peer this
device is driving means someone took the mouse over there: the device stops driving it and lets it in. Only when both crossed at
the same moment (the own `ctl_enter` is still without `ctl_ack`) does one give way: the device with the higher id answers
`{"t":"ctl_leave","reason":"loop"}`. Trackpad and mirror input (`ptr_*`/`key`/`action` without `ctl_enter`) from a peer this
device is driving is still answered with `ctl_busy` (holder = its own name).

**No stray state.** When the lease holder's session ends for any reason (bye, socket error, liveness timeout,
Disconnect, app quit) a target immediately hides its virtual cursor, releases every held key and button, drops the
lease and clears its "Controlled by" status; as a safety net it does the same if it receives no message at all from
the holder for 10 s. A controller likewise restores its own cursor, input and status immediately when the target's
session ends.

**Smooth hand-off.** Entering: the controller keeps its own cursor visible (frozen at the edge) until `ctl_ack`
arrives, then hides it; the target fades its virtual cursor in over about 120 ms at the matching edge position and
applies the first `ptr_move` deltas without discarding any. Leaving: the target sends `ctl_leave` as soon as the
cursor is pushed past the entry edge and fades its cursor out over about 120 ms while it keeps following the motion;
the controller shows its cursor at the matching edge point plus the sideways travel at once. There is no moment at
which the user has no cursor on any device.

Targets show their state ("Controlled by Shazan's MacBook"); controllers show theirs ("Controlling Pixel 9 ·
press Esc three times to return"). `key_state`, `clip` and file transfers are never affected by leases.
A controller that receives `ctl_busy` stops forwarding and restores its local cursor without sending
`ctl_leave`. An implicit lease
whose holder has a button down is kept until the 5 s button watchdog instead of the 1500 ms idle timer.

### 8.7 Screen mirror ("touchscreen" mode)

A `mirror_sink` (phone) shows a `mirror_source`'s (Mac/PC) screen live and sends absolute input. Latency is
the design goal: encoder in real-time mode, no B-frames, decode straight to a surface, drop late frames.

```json
sink→source   {"t":"mirror_start","codecs":["hevc","h264"],"maxW":1600,"maxH":1000,"fps":60,"bitrate":8000000}
source→sink   {"t":"mirror_info","codec":"h264","w":1512,"h":982,"fps":60,"display":{"w":3024,"h":1964}}
sink→source   {"t":"mirror_key"}                // please send a keyframe now (after loss/decoder reset)
sink→source   {"t":"mirror_ack","pts":123456}   // every `ackEvery` frames (default 10): flow control
either        {"t":"mirror_stop"}
```

Video frames travel inside the encrypted envelope as inner binary frames:

```
byte 0        : 0x03  (kind = video frame)
bytes 1..8    : u64 big-endian  pts in microseconds (source clock)
byte 9        : flags  bit0 = keyframe, bit1 = contains parameter sets (SPS/PPS/VPS)
bytes 10..    : Annex-B elementary stream (start-code prefixed NAL units) for the negotiated codec
```

Rules:
- `mirror_start` may carry `"ackEvery":N` (1–30, default 10): the sink acks every N frames. A sink that acks
  every frame (`1`, the Mac mirror window) lets the source keep only ~6 frames (≈100 ms) in flight, and the
  source caps its socket queue at ~256 KB: when the link is slower than the stream it skips frames instead of
  queueing them, so the picture stays live.
- Source: scale to fit `maxW×maxH` keeping aspect, `fps` ≤ requested, keyframe at most every 2 s and on
  `mirror_key`, parameter sets repeated with every keyframe, bitrate adaptive from `mirror_ack` lag; never
  queue more than 2 unacknowledged frames beyond the ack window (drop, don't buffer). Stop on `mirror_stop`,
  on sink disconnect, and when the sink stops acking for 3 s.
- Sink: render the newest frame, discard older undecoded frames, keep the decoder in low-latency mode. Ack
  every 10 received frames **or** every 500 ms, whichever comes first (the source may hold at most 12
  unacknowledged frames; it re-sends the last frame at ~10 fps while the screen is static so acks keep
  flowing). Decoders must tolerate SEI NAL units. H.264 keyframes = SPS, PPS, IDR; HEVC keyframes = VPS, SPS,
  PPS, SEI, IDR; 4-byte start codes; `mirror_info.display` is in pixels; `pts` is strictly increasing.
- Errors: `{"t":"error","code":"mirror_permission"}` (screen recording not granted) or `"mirror_codec"` (no
  hardware encoder), each followed by `mirror_stop`.
  Touch → `ptr_abs` (normalised to the mirrored display) + `ptr_click`/`ptr_btn`; two fingers → `ptr_scroll
  px:true`; the on-screen keyboard sends `key`. Mirror input uses the normal lease rules (§8.6).
- **Cursor shape** (cap `mirror_cursor` on the sink). A sink that shows its own pointer over the picture (a computer's
  mirror window) advertises `mirror_cursor`. A source streaming to such a sink leaves its pointer out of the frames and
  sends `{"t":"mirror_cursor","shape":"text"}` at the start and whenever its real cursor changes shape (read from the
  OS: X11 cursor names, the Windows cursor handle, the macOS system cursor). `shape` is one of `arrow` `text` `pointer`
  `wait` `progress` `crosshair` `move` `not-allowed` `ew-resize` `ns-resize` `nwse-resize` `nesw-resize` `grab`
  `grabbing`; anything unknown means `arrow`. The sink sets its own pointer to that shape over the picture, so there is
  exactly one cursor, where the user's input lands, with no video lag. Sinks without the cap (phones) keep the pointer
  drawn into the picture.
- **Choosing a display.** A source with more than one display adds `"displays":[{"id":"…","name":"DELL U2720Q","w":3840,"h":2160},…]`
  (left to right, `name` may be empty, sizes in pixels) and `"displayId"` (the one shown) to `mirror_info`. A sink that
  lets the user choose sends `mirror_start` again with `"displayId":"…"`, and repeats it in every later `mirror_start` (a new
  window size) so the picture stays on that display. Without it, or when that display is gone, the source shows the one
  its pointer is on. `id` means something only to the source. Both fields are optional: older peers ignore them.
- A source needs the OS screen-recording permission; it advertises `mirror_source` only when granted.
- A source only answers `mirror_start` from a peer whose `hello` listed `mirror_sink`. Every message below is
  optional for peers that don't know it: unknown types are ignored (rule 1), so older sinks and sources keep working.

#### Phone as source (computer or phone as sink)

The same messages and frames run the other way: a Mac (mirror window) or another phone (Screen mode) is the
`mirror_sink`, an Android phone the `mirror_source`. Differences:

```json
source→sink   {"t":"mirror_wait","reason":"consent"}             // asking the phone's user; show "Allow on your phone"
source→sink   {"t":"mirror_info","codec":"h264","w":1080,"h":2400,"fps":60,
               "display":{"w":1080,"h":2400,"corner":110}}       // corner = screen corner radius in display px (optional)
source→sink   {"t":"mirror_state","control":true,"typing":false,"locked":false}
source→sink   {"t":"mirror_stop","reason":"user"}                // reason optional: user | locked | ended | no ack |
                                                                 //   replaced | denied | timeout | codec | encoder
```

- **Consent every session.** Android requires the user to allow screen capture each time. On `mirror_start` the
  phone answers `mirror_wait` at once, then shows the system screen-capture dialog (directly when Android lets the
  app start an activity, e.g. while Universal Control is on, otherwise through a heads-up notification "<sink>
  wants to show this phone's screen · Tap to allow" with a "Not now" action). Allowed → `mirror_info` and frames.
  Refused, "Not now", or no answer within 60 s → `{"t":"error","code":"mirror_permission","reason":"denied"|"timeout"}`
  followed by `mirror_stop` (same `reason`). Sinks wait for this instead of their usual short `mirror_info` timeout
  once `mirror_wait` arrived. A `mirror_start` from the same sink while streaming re-negotiates without a new prompt;
  one from another sink stops the current stream (`mirror_stop reason=replaced`) and asks again.
- **While streaming** the phone runs a foreground service with an ongoing "Showing your screen on <sink>"
  notification and a Stop action (→ `mirror_stop reason=user`). Android's own projection end (status bar chip,
  screen lock on versions that stop capture there) → `mirror_stop` with `locked` or `ended`.
- **Encoding.** H.264 Constrained Baseline (no B-frames) by default; HEVC only when the sink lists `"hevc"` first and
  the phone has a hardware HEVC encoder. Size fits `maxW×maxH` keeping the aspect, never upscaled, then shrunk until
  the encoder accepts it. Keyframes every 2 s and on `mirror_key`, parameter sets in front of every keyframe, the
  last frame repeated every 100 ms while the screen is static. Flow control as above: at most 12 frames beyond the
  last `mirror_ack` (the encoder pauses rather than dropping), bitrate −25 % on > 150 ms ack lag, +10 % per 5 s while
  healthy, stop after 3 s without acks.
- **Rotation / resolution change**: a new `mirror_info` (new `w`/`h`/`display`), then a keyframe. Sinks reshape
  their window to the new aspect.
- **`mirror_offer`** (source→sink, `{"t":"mirror_offer"}`): the source's user just chose to show its screen on that
  computer. The computer opens its mirror window for the device and sends `mirror_start`. This is how an **iPhone** shows
  its screen: iOS starts a capture only from its own broadcast button on the iPhone, and runs it in a separate process
  that advertises `mirror_source` alone and holds the iPhone's session with that computer until the broadcast ends. The stream is view only
  (`mirror_state.control` is always false: iOS takes no injected input), so the window shows no phone buttons.
- **`mirror_state`** is sent after `mirror_info` and whenever a value changes: `control` = the phone can take input
  (AirBridge Universal Control is on; otherwise the stream is view-only and the sink shows how to turn it on and
  sends no input), `typing` = text reaches the focused field (Typing & Clipboard service on), `locked` = keyguard
  up or screen off. A sink may also start from the `ctl_target`/`type_target` caps until the first `mirror_state`.
- **Input** from the sink is ordinary §8.2/§8.3/§8.5 traffic under the implicit lease (§8.6): click → `ptr_abs` +
  `ptr_btn` down, drag → `ptr_abs` moves (≤ 120/s), release → `ptr_abs` + `ptr_btn` up (the phone injects one
  real-time stroke, so holds become long-presses); trackpad scroll → `ptr_scroll px:true` scaled by
  phone px / window pt ÷ 1.6 (the phone's scroll gain) so content follows the fingers, mouse wheel → `px:false`;
  right-click/Esc → Back (`action back` / `key` Esc), and `action home`/`recents` from the window's buttons or
  shortcuts (Mac ⌘1/⌘2, Windows Ctrl+1/Ctrl+2). The phone hides its own virtual cursor for the peer it streams to
  (the sink draws a local pointer), except while that computer controls it through a screen edge (§8.1): the pointer
  crosses into a mirrored phone as into any other, and the phone shows its cursor again.

### 8.8 Drag and drop across devices ("carry")

While a controller's pointer is captured by a target (§8.1), the user can carry files that they were dragging on
the controller across the edge and drop them on the target, like Universal Control.

```json
controller→target {"t":"drag_carry","id":3,"names":["IMG_0001.jpg","notes.txt"],"kinds":["image","file"],"count":2,"totalBytes":3150000}
controller→target {"t":"drag_drop","id":3}
controller→target {"t":"drag_cancel","id":3}
```

- **Gate.** A controller sends these only to a peer whose `caps` contain `drag_files` (and `xfer`). With any other
  peer a held button keeps blocking the capture exactly as before (§8.2): no ghost, nothing sent. Targets that don't
  know the messages ignore them (design rule 1).
- **Capture during a drag.** Normally a held button blocks capture (§8.2). A controller may capture during a
  left-button drag **only** when it knows the drag carries files and the edge leads to a `drag_files` peer; the
  push-through rule is otherwise unchanged. It then sends `ctl_enter`, then `drag_carry` at once (before `ctl_ack`).
- `id` is chosen by the controller, unique within the session. `names` holds at most 3 display names (last path
  component, folders by their own name), `kinds` the matching kind of each (`image`, `video`, `audio`, `folder`,
  `file`), `count` the number of top-level items dragged (files + folders), `totalBytes` an estimate (folders may count
  0). All fields but `id` are for display only.
- **Pointer while carrying.** Motion is the usual `ptr_move`. The held button is **not** forwarded: no `ptr_btn`
  for it, so the target never starts a drag or selection of its own. Other buttons, scroll and keys are forwarded
  as usual.
- **Drop.** On button release over the target the controller sends `drag_drop`, then sends the files to that peer
  as a normal transfer (§6, `xfer_offer` right after; folders may be zipped by the sender, e.g. `Photos.zip`). The
  capture continues: the cursor stays on the target. The controller ends its own local drag session so that nothing
  is dropped on the controller (implementation detail, see below).
- **Cancel.** `drag_cancel` when the carry ends without a drop: the cursor comes back to the controller with the
  button still held (the local drag simply continues there), `ctl_leave` in either direction, `ctl_busy`, recall
  hotkey, or the controller loses track of the button. Session loss cancels silently on both sides.
- **Target.** Accepts `drag_*` only from the peer holding its explicit (`ctl_enter`) lease; others are ignored. On
  `drag_carry` it shows a ghost (icon/thumbnail, the name or "3 items", a soft shadow) that follows its cursor, and
  replaces any earlier ghost. On `drag_drop` it hides the ghost with a short settle animation and shows a brief
  "Receiving <name> from <controller>"; the files arrive through §6 and are auto-accepted and saved as usual (§6.3).
  It hides the ghost on `drag_cancel`, on `ctl_leave` (either direction), when the lease ends for any reason, and when
  the holder's session ends.
- **Implementation notes (non-normative).** macOS controller: the drag pasteboard (`NSPasteboard(name: .drag)`)
  must have changed since the button went down; while charging the edge an invisible drop catcher window sits under
  the cursor at the edge, so the system drop on release lands there and is accepted as a copy that does nothing.
  Windows controller: an invisible, topmost OLE drop-target strip appears at the edge during a left-button drag;
  only an OLE `DragEnter` with `CF_HDROP` files on it arms the carry, and the release lands on the same strip.

### 8.9 Pro mirroring helper (Wireless debugging)

"Pro mirroring" on a computer shows and controls an Android phone **without** §8.7: the computer talks to the
phone's own Wireless debugging (adb over TLS, Android 11+) and runs the open-source scrcpy server on it. That needs
no screen-capture consent, shows no recording chip and injects input as the shell user (no accessibility service).
None of that traffic is AirBridge protocol. AirBridge only helps with setup, because many phones turn Wireless
debugging off after a restart or a Wi-Fi change:

```json
computer→phone {"t":"adb_wifi","op":"status"}
computer→phone {"t":"adb_wifi","op":"open"}
phone→computer {"t":"adb_wifi_state","dev":true,"wifi":false,"sdk":35,"opened":"direct"}
```

- **Gate.** Send `adb_wifi` only to a peer whose `caps` contain `adb_wifi`; peers without it never see it. Unknown
  `op` values are ignored.
- **`status`** - answer with `adb_wifi_state` at once.
- **`open`** - open Developer options at the Wireless debugging row (or About phone while Developer options are still
  hidden), then answer. `opened`: `"direct"` = Settings is on screen; `"notification"` = Android doesn't let the app
  open it from the background, so the phone posted a notification to tap.
- **`adb_wifi_state`** - `dev`: Developer options are on. `wifi`: Wireless debugging is on; **omitted** when the
  phone can't tell (the setting isn't public API). `sdk`: `Build.VERSION.SDK_INT`. `opened`: only in the answer to
  `open`. Routed like a control message on the computer (input half); peers that don't know it ignore it (rule 1).
- **Pairing and connection** use Android's own mechanisms: mDNS `_adb-tls-pairing._tcp` (only while "Pair device
  with pairing code" is open) and `_adb-tls-connect._tcp` (while Wireless debugging is on), instance name
  `adb-<serial>-<random>`; `adb pair host:port code`, then `adb connect host:port`. A computer matches the service to
  its AirBridge peer by the saved serial, then by the peer's IP address. The scrcpy wire protocol is scrcpy's
  (version-locked: client and server versions must match exactly).

---

### 8.10 Mirror without asking

Android asks before every screen share (§8.7) unless the app holds the `PROJECT_MEDIA` app-op, which only a shell
(adb) can grant. A computer that can run adb on the phone advertises `mirror_trust` and grants it when the phone asks:
a Mac over its Pro mirroring link (§8.9), a Windows PC with platform-tools installed over USB debugging.

```json
{"t":"mirror_trust","op":"grant","pkg":"com.shazan.airbridge"}      // phone → computer ("revoke" undoes it)
{"t":"mirror_trust_result","op":"grant","ok":true}                  // computer → phone
{"t":"mirror_trust_result","op":"grant","ok":false,"why":"setup","msg":"Finish setting up Pro mirroring…"}
```

- `why`: `setup` = not set up yet (a Mac opens its Pro mirroring setup; a Windows PC asks for the phone on USB and
  keeps watching for two minutes; either grants by itself once it can reach the phone),
  `unreachable` = adb couldn't reach the phone (Wireless debugging off, other network), `failed` = the command ran
  but the app-op isn't allowed. `msg` is a sentence the phone may show.
- The computer runs `appops set <pkg> PROJECT_MEDIA allow` (`default` for revoke) and only for AirBridge's own
  package (`com.shazan.airbridge` or a name under it); it reports success only when `appops get` reads `allow`.
- The app-op persists until the app is uninstalled. With it granted, the phone starts a share without any prompt while
  its "Mirror without asking" switch is on, and asks with its own Allow / Not now dialog while it is off. The ongoing
  "Showing your screen" notification is shown either way.

## 9. Limits and encoding

- Text frame ≤ 1 MiB; binary frame ≤ 1 MiB + 17 header bytes (+ 26 bytes of envelope overhead: 9 header,
  1 inner kind, 16 tag).
- Binary kinds: `0x01` file chunk (§6.2), `0x02` encrypted envelope (§3.6, outermost), `0x03` video frame
  (§8.7). Others reserved.
- JSON: no comments, no NaN/Infinity. Floats are IEEE doubles formatted plainly (`-0.5`, not `-5E-1`);
  senders round to at most 4 decimals so stock JSON encoders never fall back to exponent notation.
- Field names are exactly as written here (short, lowercase).
- Timestamps are Unix milliseconds (`ts`).

---

## 10. Transport abstraction

The message layer (everything above) needs only an ordered, reliable, duplex channel that delivers discrete
**text** and **binary** messages. Each implementation separates:

```
Discovery  (mDNS · Nearby · future BLE/Wi-Fi Aware)   →   finds (id, name, plat, address)
Transport  (WebSocket · Nearby payloads · future TCP/Wi-Fi Direct)   →   sendText / sendBinary / onText / onBinary / close
Session    (handshake, liveness, routing by id)        →   one per peer
Services   (clipboard, xfer, control)                  →   stateless w.r.t. transport
```

For transports without native text/binary framing, frame each message as
`u8 kind (0 = text, 1 = binary) | u32 big-endian length | payload`.

Nearby Connections (Android↔Android): one long-lived STREAM payload per direction carries the framed
messages (BYTES payloads are capped at 32 KiB). Strategy `P2P_STAR` with disruptive bandwidth upgrades
allowed, so Nearby brings up Wi-Fi Direct / hotspot links on its own - **no shared network is needed** and
transfers run at Wi-Fi speeds. The handshake is identical (§3), with mode `confirm` auto-accepted after
Nearby's own digit confirmation.

---

### 10.1 Link upgrades (Wi-Fi Direct, Android ↔ Windows)

A second, faster link between two peers that already have a ready session (LAN, or later BLE). Normative for the
`wfd_*` types; other `type` values (`hotspot` for the Mac path) are still proposals.

New `hello` caps: `wfd_host` (this device can host a Wi-Fi Direct legacy group; Windows after at least one
successful start), `wfd_join` (can join one; Android API ≥ 29).

```json
{"t":"link_request","lid":7,"why":"xfer|mirror|user","bytes":734003200,"types":["wfd_legacy","wfd_go"]}
{"t":"link_offer","lid":7,"type":"wfd_legacy","cred":"derived","gen":0,"ssid":"DIRECT-AB-7KQ2M9XA","sec":"wpa2",
 "band":"2.4|5|unknown","addr":["192.168.137.1"],"port":47632,"ttl":120}
{"t":"link_ready","lid":7,"addr":"192.168.137.23","freq":5180,"sta":"kept|dropped|none"}
{"t":"link_fail","lid":7,"reason":"no_go_support|hotspot_active|radio_off|join_failed|no_ip|approval_denied|vpn|api_level|timeout|busy|user"}
{"t":"link_done","lid":7,"reason":"idle|ttl|user|lost"}
```

- `lid` is chosen by whoever starts the link and is unique per session; desktops choose lids from 2^30 upwards and
  phones from 1, so they never collide. A host may send `link_offer` unsolicited (host-initiated link, e.g. "Send
  fast" on the PC); a `link_offer` without a prior `link_request` is valid. All `link_*` messages travel inside §3.6
  envelopes.
- `wfd_legacy` (T1): the **Windows** side hosts a Wi-Fi Direct legacy group and the phone joins it as a normal Wi-Fi
  client; the Windows side is the WebSocket host (`addr`/`port` in `link_offer`). `wfd_go` (T2): the **phone** is the
  group owner and Windows joins as a Wi-Fi client; the phone sends `link_offer` with no `addr`, and after
  `link_ready{addr}` the Windows side is still the WebSocket host (it sends the address of its own new interface).
- `cred:"derived"`: no password is sent. Both sides compute the credentials from the pairing key `K` (below).
  `cred:"inline"` with a `psk` field is allowed for a pre-existing network.
- `addr` is a list of candidates (IPv4 first, then IPv6 link-local); `port` is the port actually bound (§2.2).
- Timing: the whole link must be ready within **30 s** of `link_request`; `ttl` (default 120 s) is extended while
  bytes flow; either side sends `link_done` after 20 s idle or at `ttl`. A `link_fail` or no `link_ready` within
  20 s stops the host side and the requester falls back to the existing link.
- The `xfer_offer` that triggered the upgrade is **held** by the sender until the new session is `ready`, then sent
  on it. Migration is make-before-break: dial the new link, handshake (§3), send `bye replaced` on the old
  session. **Exception to §3.4:** a device may dial the `addr` of an active `lid` even though it already has a
  ready session with that peer, and the "do not redial after `bye replaced`" rule does not apply to the session
  that was replaced by a link upgrade (it must be redialled when the link ends, so LAN/BLE comes back). Either side
  may redial the previously replaced path as soon as `link_done` has been sent or received, while the link session
  is still open (up to 3 s); the link session is then closed with `bye replaced`.

**Credential derivation** (fixed per pairing, never rotated by time: Android caches its per-app join approval by
SSID + security type, so a changing SSID would bring the approval dialog back every time):

```
wk   = HKDF-SHA256(ikm = K, salt = "airbridge/v2/wfd", info = hostId | "|" | clientId | "|" | u8(gen), 32 bytes)
ssid = "DIRECT-AB-" + base32(HMAC-SHA256(wk, "ssid")[0..5))      // RFC 4648 base32, 8 chars, no padding
psk  = base64url(HMAC-SHA256(wk, "psk")[0..24))                  // 32 ASCII chars
```

`gen` starts at 0; a "rotate Wi-Fi key" action bumps it and costs one more approval dialog. A re-pair changes `K`.
`hostId` is the WebSocket host's device id and `clientId` the dialing peer's id (as in §3.3).

## 11. Example session

```
C→H  {"t":"hello","v":2,"id":"a1…","name":"Pixel 9","plat":"android","app":"2.0.0","caps":["clip","xfer","ctl_target","trackpad","mirror_sink"],"nonce":"…","pk":"BA…","screen":{"w":1080,"h":2400}}
H→C  {"t":"hello","v":2,"id":"b2…","name":"Shazan's MacBook Pro","plat":"macos","app":"2.0.0","caps":["clip","xfer","ctl_source","ctl_target","mirror_source"],"nonce":"…","pk":"BA…","paired":true}
C→H  {"t":"auth","mac":"…"}
H→C  {"t":"auth_ok","mac":"…"}
H→C  {"t":"key_state","caps":false}
C→H  {"t":"clip","kind":"text","text":"hello","ts":1762070400000}
H→C  {"t":"ctl_enter","edge":"left","rel":0.31}
H→C  {"t":"ptr_move","dx":4,"dy":1}
H→C  {"t":"key","hid":11,"down":true,"mods":0,"text":"h"}
H→C  {"t":"key","hid":11,"down":false,"mods":0}
C→H  {"t":"ctl_leave","edge":"left","rel":0.35}
H→C  {"t":"xfer_offer","id":1,"files":[{"i":0,"name":"notes.txt","size":12}],"total":12}
C→H  {"t":"xfer_accept","id":1,"window":8388608}
H→C  <binary 0x01 | id=1 | i=0 | off=0 | 12 bytes>
H→C  {"t":"xfer_done","id":1}
C→H  {"t":"xfer_ack","id":1,"received":12}
C→H  {"t":"xfer_complete","id":1,"ok":true,"saved":["notes.txt"]}
C→H  {"t":"ping","ts":…}
H→C  {"t":"pong","ts":…}
```

---

## 12. Codebase contracts (how the input and network halves meet)

Each app is split into a **network half** (discovery, sessions, pairing, clipboard, files) and an **input
half** (controller + target behaviour, layouts, trackpad/keyboard UI). They meet through one small bus object
so the halves can be developed in parallel. The exact shapes are in each repo's `PeerBus` file:

- Android: `app/src/main/java/com/shazan/airbridge/net/PeerBus.kt`
- macOS: `AirBridge/PeerBus.swift`
- Windows: `AirBridge/PeerBus.cs`

The network half **implements** `send/broadcast/sendBinary/peers` and **calls** the registered handlers; the
input half **registers** the handlers and **calls** `send/broadcast/sendBinary`. Control-type messages routed
to the input half are exactly: `ctl_enter`, `ctl_leave`, `ctl_ack`, `ctl_busy`, `ptr_move`, `ptr_scroll`, `ptr_btn`,
`ptr_click`, `ptr_abs`, `key`, `key_state`, `action`, `mirror_start`, `mirror_info`, `mirror_key`,
`mirror_ack`, `mirror_stop`, `drag_carry`, `drag_drop`, `drag_cancel`, plus `error` messages whose `code` starts with `mirror_`. Inner binary frames of
kind `0x03` (video) are routed to the input half's binary handler; kind `0x01` (file chunks) stays in the
network half. Encryption/decryption (§3.6) is entirely the
network half's job - the input half only ever sees plaintext messages.

(The example in §11 shows messages in the clear for readability; on the wire every message after `auth_ok`
is inside a `0x02` envelope.)

---

## 13. Phone notifications and calls on the computer

A phone (`notif_source`, `call_source`) shows its notifications and calls on paired computers (`notif_sink`,
`call_sink`), which can dismiss, reply, press a notification's buttons, open it on the phone, and answer, decline
or end calls. A source sends `notif_*` only to peers whose `caps` contain `notif_sink` and `call_state` only to peers
with `call_sink`; a sink sends commands only to a peer that advertised the matching `_source` cap. Peers that
don't know these types ignore them (design rule 1). Everything travels inside the §3.6 envelope, only between
paired devices; nothing is relayed or uploaded anywhere.

On the phone both features are **opt-in** and off by default ("Show phone notifications on your computers",
"Calls on your computer" in Settings). Android needs the user to allow notification access for the first and the
Phone permission (optional: Contacts for the caller's name and photo, Nearby devices for the proximity beacon,
§13.5) for the second.

Computers are sources too (Windows, Linux, macOS). A Mac reads its delivered notifications from Notification Center's
own store (Full Disk Access) and carries out `notif_dismiss` and `notif_reply` the way a person would, through
Accessibility: it finds the notification by title and body on screen (banner, alert) or, if it is already in the
list, opens the Notification Center list for a moment (expanding a stack if needed), presses Close, or Reply, types
the text and presses Send, and closes the list again. It marks `reply:true` on apps whose banners offer Reply
(Messages, WhatsApp, Telegram, Slack, Discord, Signal). `notif_action` is answered `no_action`.

### 13.1 Source → sink

```json
{"t":"notif_state","notifs":true,"calls":false}                      // after ready and whenever it changes
{"t":"notif_state","notifs":false,"calls":false,"why":"off|no_access"}
{"t":"notif_reset"}                                                  // forget every notification of this phone
{"t":"notif_icon","pkg":"com.whatsapp","png":"<base64 PNG, 96×96>"}
{"t":"notif_post","key":"9f2c…","pkg":"com.whatsapp","app":"WhatsApp","title":"Asha","text":"See you at 6",
 "sub":"…","ts":1762070400000,"cat":"msg","conv":"Family",
 "msgs":[{"from":"Asha","text":"Hi","ts":…},{"me":true,"text":"Hello","ts":…}],
 "reply":true,"reply_label":"Reply","acts":[{"i":1,"label":"Mark as read"}],"alert":true}
{"t":"notif_remove","key":"9f2c…"}
{"t":"notif_result","key":"9f2c…","op":"dismiss|reply|action|open","ok":false,"reason":"gone|no_reply|no_action|off|failed"}
```

- `notif_state`: `notifs` = this phone forwards notifications now; `calls` = it reports calls. `why` (only with
  `notifs:false`): `off` = turned off on the phone, `no_access` = turned on but notification access is not allowed
  (the sink may say "Allow notification access for AirBridge on your phone"). A sink that receives `notifs:false`
  removes everything it shows from that phone.
- After every `ready`, the source sends `notif_state`, then `notif_reset` followed by the notifications currently on
  the phone as `notif_post` with `alert:false` (a quiet resync: listed, no banner, no sound).
- `key` is opaque, at most 64 characters, stable while the notification exists (Android: a hash of its key). A
  `notif_post` with a known `key` replaces that notification.
- Sources so far: Android phones, and Windows PCs (the packaged build: Windows grants notification access only to
  apps with package identity). A Windows source sends `cat:"other"`, `reply:false` and no `acts` (Windows offers no
  way to press another app's buttons): its entries can be cleared, not answered. Its `notif_order` is newest first.
- `notif_icon` comes once per session per `pkg`, before that app's first `notif_post`. Sinks may cache it by `pkg`.
- `{"t":"notif_order","keys":["9f2c…","…"],"silent":["…"]}`: the phone's shade order, top first, of every forwarded
  `key`; `silent` = the ones under the shade's Silent header (low/min importance). Sent after the resync and whenever
  the order or sections change (posts, removals, ranking updates; coalesced over ~250 ms). A sink lists notifications
  in this order and in these sections; keys it doesn't know are ignored, and one posted after the last order goes on
  top until the next. Sources that never send it: newest first, status entries (`kind`) as Silent.
- `notif_post` fields: `app` display name; `title` ≤ 200 chars, `text` ≤ 2000 (longer values end with `…`); `sub`
  optional sub-text; `ts` when it was posted; `cat` one of `msg`, `email`, `call`, `alarm`, `event`, `social`,
  `other`; `conv` group conversation title (optional); `msgs` the last ≤ 6 messages of a conversation, oldest first,
  each with `from` (sender name) or `me:true` (the phone's user); `reply` = the notification takes a text reply
  (`reply_label` = its button title); `acts` ≤ 3 other buttons, `i` = the index to send back; `alert` = show a banner
  and play a sound (false for quiet updates and resyncs); `kind` (optional) marks a status entry: `ongoing` (VPN
  active, USB, media playing, a download, a foreground service: the phone can't clear it) or `silent` (filed under
  Silent on the phone). A status entry is listed like the phone's shade lists it but never shows a banner, plays a
  sound or counts as unread, whatever `alert` says; sinks treat an unknown `kind` as `silent`. Absent = an
  ordinary notification.
- `notif_result` answers every command (§13.2) with its outcome, to the sink that sent it. `gone` = no such
  notification any more, `no_reply` / `no_action` = it has no reply / no such button, `off` = forwarding is off.
- What a source forwards (Android): the whole shade, so the sink's list mirrors it. Ongoing, foreground-service,
  media and system notifications go as `kind:"ongoing"`; low/min importance ones (except conversations), status
  categories and the system UI's as `kind:"silent"`. Left out: group summaries (their children carry the content),
  empty ones, AirBridge's own, and apps the user muted. While the phone is locked and the user chose to hide sensitive
  content on the lock screen, they go with the contents hidden; the full version follows (quietly) at unlock. Floods
  are rate limited per app (newest version per `key` wins), status entries more tightly (they can change every
  second: a download's progress, a timer).

### 13.2 Sink → source

```json
{"t":"notif_sub","notifs":true,"calls":true}       // the sink's own switches; default true when never sent
{"t":"notif_dismiss","key":"9f2c…"}                // clear it on the phone
{"t":"notif_reply","key":"9f2c…","text":"On my way"}   // ≤ 4000 chars
{"t":"notif_action","key":"9f2c…","i":1}           // press acts[i]
{"t":"notif_open","key":"9f2c…"}                   // open it on the phone (best effort)
```

- `notif_sub`: a sink whose user turned notifications (or calls) off sends `notifs:false` (`calls:false`); the source
  then sends it nothing of that kind until `true` arrives (which triggers a resync). Sent after `ready` and on change.
- `notif_dismiss` on success: the source sends `notif_remove` for that key to every sink (the requester included).
- `notif_reply` (Android): the reply action's `RemoteInput` is filled with `text` and its `PendingIntent` is sent,
  as a watch would. The app normally updates or removes the notification, which arrives as `notif_post` /
  `notif_remove`.
- `notif_open` starts the notification's content intent on the phone; Android may refuse to open an app from the
  background, so `ok:true` only means the intent was sent.

### 13.3 Calls

```json
S→K {"t":"call_state","id":"c3-mxk2a1","state":"ringing","name":"Asha","number":"+91 98765 43210",
     "muted":false,"speaker":false,"can":["answer","decline"]}
S→K {"t":"call_state","id":"c3-mxk2a1","state":"active","since":1762070412000,"muted":false,"speaker":true,
     "can":["end","mute","speaker"]}
S→K {"t":"call_state","id":"c3-mxk2a1","state":"ended","muted":false,"speaker":false,"can":[]}
K→S {"t":"call_action","id":"c3-mxk2a1","op":"answer|decline|end|mute|unmute|speaker_on|speaker_off"}
S→K {"t":"call_result","id":"c3-mxk2a1","op":"answer","ok":false,"reason":"no_call|no_permission|off|failed"}
```

- One `call_state` per change. `id` is chosen by the source, unique per call; `state` is `ringing`, `active`, `held`
  or `ended` (sent once, then the call is forgotten). `name`/`number` are optional (as the phone's dialer shows the
  caller). `since` = when the call was answered (Unix ms) for the duration. `can` = the actions the sink may offer.
- A newly ready sink receives the current call (if any) right after `notif_state`.
- A source refuses a `call_action` whose `id` is not the current call or whose `op` doesn't fit its state
  (`no_call`): a late click never answers or ends a different call.
- **Audio stays on the phone** (earpiece, speaker or Bluetooth headset). Android does not let apps carry cellular
  call audio over the network, so sinks show the controls only and say so. Android may turn the phone's speaker on
  when a call is answered from a computer (user setting). Mute and speaker are best effort; `call_state` reflects
  what the phone reports.
  A computer with `call_audio` can still carry the audio over Bluetooth (§13.4); that never goes over AirBridge.

### 13.4 Call audio through the computer (Bluetooth hands-free)

**Status.** Windows and Linux carry call audio; macOS can't. On macOS (tested 26.5 on Apple silicon, and reported on
27) the Bluetooth daemon accepts a voice (SCO) link only for audio its own code set up, and `IOBluetoothHandsFreeDevice`
never even brings up the service level connection to an Android phone; no public API, entitlement or setting changes
that, so the Mac app does not advertise `call_audio`. Windows uses its native hands-free role (what Phone Link uses:
`PhoneLineTransportDevice`, restricted capability `phoneLineTransportManagement`, package identity), and Windows then
owns the audio path (the default communications microphone and speakers). Linux uses PipeWire/BlueZ's hands-free role
(`hfp_hf`, on by default) and links the call's Bluetooth nodes to the default speakers and microphone. Both make the link
only when the user answers on the computer or picks the computer in the call's Audio menu, and let go when the call ends.

A computer can be the phone's Bluetooth **Hands-Free unit** (HFP "HF"; the phone is the Audio Gateway), the way
Phone Link and headsets do it: the user talks and listens on the computer's microphone and speakers. The audio
travels over Bluetooth (SCO), never over AirBridge. The phone and the computer must be paired over Bluetooth
classic first (the computer's "Talk from your Mac" setup guides this). Two small messages help the computer
route the audio well:

```json
K→S {"t":"call_audio_hello","bt_name":"Shazan's MacBook Pro","bt_addr":"F0:18:98:11:22:33"}
S→K {"t":"call_audio_state","bt":true,"bt_name":"Shazan's Mobile","headset":"Galaxy Buds2"}
```

- `call_audio_hello` (computer → phone, only to peers with `call_audio_info`): the computer's own Bluetooth name
  and address, sent after `ready` and when they change. The phone uses them to leave the computer out when it
  looks for headsets (while connected as a hands-free unit the computer shows up as one). Both fields optional.
- `call_audio_state` (phone → computer, only to peers with `call_audio`): after `ready`, after every
  `call_audio_hello`, and when Bluetooth or the phone's audio devices change (unchanged states are not resent).
  `bt` = Bluetooth is on (absent if unknown); `bt_name` = the phone's Bluetooth name (absent without the
  `BLUETOOTH_CONNECT` permission), used to find the phone among the computer's paired devices; `headset` = name
  of another Bluetooth headset (HFP, LE Audio, hearing aid) the phone uses for calls, absent if none. Android
  prefers its current communication device and otherwise reports any connected call headset, since new calls
  go to it.
- Routing on the computer (macOS): audio goes where the call is answered, and the user can move it either way
  from the computer or from the phone's own dialer.
  - **No link without a call.** While the phone has a call (ringing or active, from `call_state`), the computer is
    set up (paired, Bluetooth and microphone allowed) and `headset` is absent, the computer brings up the
    hands-free service level connection *without audio*, so the phone's dialer lists the computer as an audio
    route. It is dropped when the call ends. If it can't be set up (out of range) the computer doesn't retry by
    itself during that call. With `headset` present there is no link at all, and the computer says "Your phone
    is using <headset>"; if `bt` is false it says Bluetooth is off on the phone.
  - **Audio the phone opens by itself** is refused while the call rings (no in-band ringtone on the computer) and
    during a 5-second grace window after the link comes up, after the call is answered on the phone, and after
    the user moved audio back to the phone: Android routes calls to a headset that just connected (or to the
    active headset on answer) on its own. Outside those times a phone-opened audio connection is taken as the
    user picking the computer in the dialer, and the computer carries the call (its call window shows "Mac").
    When the phone closes the audio (earpiece or speaker picked there) the computer shows the phone as the route
    and keeps the audio-less link for the rest of the call.
  - **Answered on the computer** or "Audio: Mac" picked there: the computer opens the audio itself.
  - Risks of the heuristic: if Android retries its automatic routing after the grace window, the call comes to the
    computer unasked (shown, one click to move back); a dialer pick inside the grace window is refused once.
- The computer plays the call through the microphone and speakers picked for the call in its call window
  (remembered for the next call when present); it never changes the system's default devices.
- The hands-free audio is narrowband (CVSD, 8 kHz): macOS's hands-free unit does not offer wideband (mSBC).

### 13.5 Caller identity, true mute/speaker state, audio devices, and where a call rings

Caps: both sides add `call_ring` (alongside `call_source` / `call_sink`). A source sends `call_presence` and
`call_beacon` only to sinks with `call_ring` that didn't turn calls off (`notif_sub`); a sink sends `call_ring` only to
a source with `call_ring`. `call_photo` and the new `call_state` fields need no cap: older sinks ignore them.

```json
S→K {"t":"call_state","id":"c4-mxk2b0","state":"ringing","muted":false,"speaker":false,"can":["answer","decline"],
     "name":"Asha Kapoor","number":"+91 98765 43210","label":"Mobile"}
S→K {"t":"call_photo","id":"c4-mxk2b0","jpg":"<base64 JPEG, square, 128 px>"}
S→K {"t":"call_presence","screen":true,"locked":false,"touch":true,"idle_ms":2500}
S→K {"t":"call_beacon","on":true,"key":"<base64, 16 bytes>","uuid":"754338F5-9682-4D7A-9A60-84968B058DDE","period":900}
S→K {"t":"call_beacon","on":false}
K→S {"t":"call_ring","id":"c4-mxk2b0","phone":"silent|ring"}
```

**Who is calling.** `call_state` may carry `label` (≤ 40 chars): the number's type in the phone's contacts, localised
on the phone ("Mobile", "Work", a custom label). `name` is the contact's display name when the user allowed Contacts,
else the name the phone app shows; `number` is in international form with the country code, formatted for reading
("+91 98765 43210"; Android: `formatNumberToE164` then `formatNumber`; short codes stay as they are). Sinks show the name prominently, else the number, else "Unknown Caller", and use the
label only together with a name. `call_photo` is the contact's photo (or, without Contacts, the photo in the phone
app's call notification): a square JPEG, base64 ≤ 60 000 chars, sent once per call and sink **before** the first
`call_state` that names that `id` (and again, before the call, to a sink that connects mid-call). Sinks crop it round;
without a photo they show the initials (or a person glyph) on a neutral grey disc. Android gets the ringing
number from `ACTION_PHONE_STATE_CHANGED` (`EXTRA_INCOMING_NUMBER`, given only with the Call logs permission; the call
history is never read) and looks it up in Contacts, so the first `call_state` already names the caller even on phones
whose call screen posts no notification while ringing (vivo). When telephony reports a ringing call before anything
names the caller, the source waits up to 800 ms for it before the first `call_state`.

**Mute and speaker are the phone's real state.** While a call is active the source watches the microphone mute
(Android: `ACTION_MICROPHONE_MUTE_CHANGED` + `isMicrophoneMute`) and the speaker (communication device on API 31+,
`isSpeakerphoneOn` before; plus a 1 s poll as a fallback) and sends `call_state` whenever either changes - whether the
change came from a sink or from the phone's own call screen. A sink's Mute / Speaker buttons send `call_action` and
then show only what the next `call_state` reports (no optimistic toggling). When the sink itself carries the call
audio (Bluetooth hands-free, §13.4), its Mute button mutes the computer's microphone instead. The phone never
forces a call route by itself: forcing one locks out the phone app's own audio choices.

**Presence (`call_presence`).** What the phone knows about its user, sent after `ready`, whenever the screen turns on or
off or the phone is unlocked, after a tap at most every 4 s, and right before the first `call_state` of a ringing call.
`screen` = display on, `locked` = keyguard showing, `idle_ms` = ms since the user last unlocked or touched the phone
(absent = not known), `touch` = the phone sees individual taps (Android: the optional accessibility service reports
clicks and window changes; nothing is read), so `idle_ms` is precise. A screen turned on by the incoming call itself is
not interaction (an unlock reported within 3 s after a ring woke a dark screen is ignored). The sink adds the time since
the message arrived to `idle_ms`. The phone is **in use** when `screen && !locked` and, if `touch`, `idle_ms < 10 s`
(without `touch`, a lit, unlocked screen counts as in use).

**Proximity beacon (`call_beacon`).** While calls are on, a `call_ring` sink is connected and Bluetooth advertising is
allowed, the phone advertises a non-connectable BLE beacon (Android: low-power mode, medium TX power): the advertisement
holds the 128-bit service UUID above and the TX power level; the scan response holds service data for that UUID: an
8-byte rotating id = the first 8 bytes of HMAC-SHA256(`key`, ASCII `airbridge-beacon` ‖ `epoch` as 8 bytes big-endian),
`epoch` = ⌊unix seconds / `period`⌋. `key` is random per phone (16 bytes), created once and sent only inside the
encrypted session; the advertisement is restarted with a new id at each epoch. `on:false` = not advertising (calls
off, no permission or no BLE advertiser); the sink then stops looking for that phone. Sinks scan only while their ring
setting is Smart, accept ids for epoch −1…+1 and estimate the distance from RSSI: the median of the last 6 s, smoothed
(EMA 0.35), d = 10^((TX − 59 − RSSI) / 22) m (TX = advertised power, −7 dBm if absent); **near** below 1.0 m, **far**
again above 1.6 m (hysteresis), **unknown** after 12 s without a packet (treated as far).
Test vector: key = bytes 0x00…0x0f, unix ms 1762080300000, period 900 → epoch 1957867 → id `48dfa4903066889a`
(docs/test-vectors/call-experience.jsonl).

**Where it rings.** Each sink decides for itself when a call starts ringing (setting "Ring on this Mac":
Smart / Always / Never; Always rings, Never shows the call silently). Whenever a sink rings it asks the phone to keep
quiet: the user never hears both. Smart:

| | sink rings | asks the phone to keep quiet |
|---|---|---|
| (a) user at the computer: last keyboard/mouse input < 10 s ago, screen awake and unlocked | yes | yes |
| (d) phone in use (see Presence) | no | no |
| (b) neither, phone **near** (or, with no proximity reading at all, input on the computer < 60 s ago) | yes | yes |
| (c) neither, phone far, or no reading and the computer idle | no (banner only) | no |

At the computer *and* using the phone: the more recent input wins. A phone without `touch` ("screen on and unlocked")
is a weak sign and loses to any input on the computer within the last 60 s. While it rings the sink re-checks every
second and on every `call_presence`: "at the computer" and "near" only ever switch on for that call, "using the phone"
can take over at any time (picking the phone up quiets the computer). The sink **starts** ringing only within the
first 3 s of the call; after that it can only stop (a ring that starts 8 s in feels broken).
The ringing sink can be silenced for that call with a volume key (the call keeps showing).

**One computer rings** (cap `call_ring_pick` on both sides). With several computers connected, each still decides by the
rules above whether it *would* ring, but rings only when the phone picks it, so exactly one rings:

```json
K→S {"t":"call_ring_claim","id":"c4-mxk2b0","wants":true,"input_ms":1200,"near":false}
S→K {"t":"call_ring_pick","id":"c4-mxk2b0","ring":true}
```

- A sink sends `call_ring_claim` when the call starts ringing and again whenever `wants`, `near` or "input within
  10 s" changes. `wants` = it would ring (Smart / Always / Never; false during its Focus / DND), `input_ms` = ms since the
  last keyboard/mouse input (absent while locked or unknown), `near` = the phone's beacon reads near.
- The source answers every claimant with `call_ring_pick` (`ring:true` to one, `false` to the rest) at the first claim
  and whenever the pick changes. It picks among `wants:true`: input within 10 s first, then the most recent input, then
  `near`, then the lowest peer id. The pick may move only in the first 3 s of the call; after that the one ringing keeps
  it until it withdraws (then nobody starts). The phone in use makes every sink withdraw by the rules above.
- Only the picked sink rings and sends `call_ring` `phone:"silent"`. A sink whose source lacks the cap decides alone. The
call shows on every device and can be answered anywhere in every case. `call_ring` with `phone:"silent"` asks the
source to keep its ringer quiet for that call. Android, with notification access: the listener requests
`HINT_HOST_DISABLE_CALL_EFFECTS`, which stops both the ringtone and the vibration (as a watch does), and clears it when
the call stops ringing. Without notification access it lowers the ring volume to 0 instead (most phones then still
vibrate; a phone already on vibrate/silent is left alone) and restores it when the call stops ringing, unless the user
changed the volume or ringer mode meanwhile. A
`call_ring` for a call that is not ringing any more is ignored. `phone:"ring"` is valid and currently a no-op.

**Call audio devices (`routes`).** While a call is active the source adds where it can play the call and which one it
uses, and sends a new `call_state` whenever either changes - also when the user switches in the phone's own call screen:

```json
S→K {"t":"call_state","id":"c4-mxk2b0","state":"active",…,"can":["end","mute","speaker","route"],
     "routes":[{"id":"phone:earpiece","kind":"earpiece"},{"id":"phone:speaker","kind":"speaker"},
               {"id":"phone:bt:AA:BB:CC:DD:EE:01","kind":"bt","name":"Galaxy Buds2"},
               {"id":"phone:bt:AA:BB:CC:DD:EE:02","kind":"bt","name":"Shazan's MacBook Pro","computer":true}],
     "route":"phone:earpiece"}
K→S {"t":"call_action","id":"c4-mxk2b0","op":"route","dev":"phone:bt:AA:BB:CC:DD:EE:01"}
```

- `routes` (≤ 12): `id` = `phone:<kind>` for built-in devices, `phone:<kind>:<address>` for headsets (≤ 80 chars);
  `kind` = `earpiece`, `speaker`, `wired`, `usb`, `bt` (hands-free/SCO), `ble` (LE Audio), `hearing_aid`; `name` = the
  headset's name (absent for the earpiece and speaker: sinks call the earpiece by the phone's name, the speaker
  "Speaker"); `computer:true` = that headset is a connected computer's own hands-free link (§13.4) - sinks show it as
  "This Mac", not as a phone route. `route` = the id in use (absent if unknown). Android: `availableCommunicationDevices`
  and `communicationDevice` on API 31+ (checked every second during the call); before that earpiece, speaker and
  whatever wired or Bluetooth headset is connected.
- `call_action` `op:"route"` with `dev` = one of those ids moves the call there (`can` contains `route` while active or
  held; a missing or unknown `dev` is malformed / `failed`). Android: the speaker goes through the phone app's own
  Speaker notification button when it has one; otherwise, and for headsets, `setCommunicationDevice` - which then takes
  priority over the phone app's own audio button until the call ends or another pick here. Choosing the earpiece first
  releases anything AirBridge forced (back to the phone's own choice) and forces the earpiece only if a headset would
  otherwise keep the call. Older sources (no `routes`, no `route` in `can`) only take `speaker_on` / `speaker_off`.
- Moving the call onto the computer itself is not a phone route: the computer connects as the phone's hands-free unit
  (§13.4). The phone's own call screen also lists the computer as a Bluetooth device, so the user can move the audio
  there (or back) from the phone too; the next `call_state` reports it as the `computer:true` route.

## 14. Device battery

A device that wants its battery shown elsewhere (a phone on a Mac or a PC, a laptop PC on a Mac) sends `dev_battery` to
every ready peer that advertised the `battery_sink` cap:

```json
{"t":"dev_battery","pct":87,"charging":true,
 "accessories":[{"id":"bt:aa:bb:cc:dd:ee:01","name":"WH-1000XM5","kind":"headphones","pct":60,"charging":false}]}
```

`pct` is 0–100. It is sent once when the peer becomes ready and again whenever `pct`, `charging`, or the connected
`accessories` list changes (never for temperature or voltage changes). The sink shows the entry only while that peer is
connected and removes it on disconnect. A PC without a battery sends nothing. Nothing else about the device is sent. The
Mac lists the entry in the system's own battery list, so it shows in the Batteries widget (a phone with the phone picture,
a computer with the neutral symbol).

- `accessories` (optional): connected Bluetooth accessories whose battery level is known to the sender. Each item holds
  `id` (stable identifier scoped to the sender), `name` (display name), `kind` (`headphones`, `earbuds`, `watch`,
  `speaker`, `keyboard`, `mouse`, or `accessory`), `pct` (0–100), and `charging` (boolean, default `false`). Omitted when
  empty. Backward-compatible: older peers ignore `accessories`. Sinks that combine accessories from multiple devices may
  deduplicate multipoint accessories connected to more than one device by normalized name.

## 15. Screen time

A device that wants its screen time shown on a computer (the AirBridge widget and Screen Time page on a Mac, the Screen
Time window on Windows) sends it to every ready peer that advertised the `screentime_sink` cap. Any platform can send it: a phone, a Windows or Linux PC, another Mac.

```json
{"t":"screen_time","days":[
  {"day":"2026-11-21","s":30000,"hours":[…24 values],"apps":[…]},
  {"day":"2026-11-22","s":34200,"hours":[0,0,0,0,0,0,0,0,1800,2400, … 24 values],
   "unlocks":41,"notifs":120,"first":25920,
   "apps":[{"id":"com.whatsapp","name":"WhatsApp","s":5400,"opens":38,"notifs":64,"cat":"social"},
           {"id":"com.android.chrome","name":"Chrome","s":1800,"opens":9,"notifs":0}]}
]}
{"t":"screen_time_icon","id":"com.whatsapp","png":"<base64 PNG, at most 96 KiB, 96×96 or smaller>"}
```

- `day` is the sender's own calendar date, `yyyy-MM-dd`. `s` is the time the screen was on with something in use that day,
  in seconds, as the sender's OS measures it (Android: time an app is visible, from `UsageStatsManager` events; Mac: macOS's
  own app-focus records when allowed, else the app in front while someone is at it; Windows and Linux: the app in front while
  someone is at the computer).
- At most 31 days, newest last. Every day should carry `hours` (exactly 24 values, seconds per hour) and `apps` (at most 50,
  most used first; an app with no time but notifications may be listed); a day with only `s` still works. A receiver clamps
  every value to what a day or an hour can hold and drops a message that does not parse.
- Optional, for the Mac's Screen Time page (Apple's Screen Time and Digital Wellbeing numbers), sent only by devices that can
  count them: per day `unlocks` (pickups), `notifs` (notifications shown) and `first` (first use, seconds after local
  midnight); per app `opens` (times it came on screen), `notifs` and `cat`, one of `social`, `entertainment`, `games`,
  `productivity`, `creativity`, `reading`, `travel`, `shopping`, `health`, `utilities`, `other` (unknown words are dropped).
- `id` is the app's own identifier (Android package name, macOS bundle id, Windows executable name). `name` is what people
  see. The same `id` on two devices is one app.
- Send after `ready` and then at most every 5 minutes while the numbers change. A receiver keeps the last 30 days per device,
  and replaces a day it already has when the sender sends that day again.
- `screen_time_icon` is sent at most once per session per `id`, for the most used apps of the days sent.
- A sender that advertises `screentime_source` answers `{"t":"screen_time_request"}` with a fresh `screen_time` at once (at
  most every 10 s per peer). A sink sends it when someone is looking (its Screen Time page or menu opens), so the numbers are
  current without reporting more often in the background. Receivers may cache icons by `id`.
- On a phone it is opt-in (it needs the usage access permission). Nothing is relayed: a sink only shows its own paired devices,
  and forgets a device's numbers when that device is forgotten.


## 16. Unlock with a computer's fingerprint

A computer that has just checked its owner's fingerprint asks a phone to open; the phone enters the lock the user
enrolled in AirBridge (a pattern, PIN or password) as genuine touch, through the accessibility services, onto whatever
is in front — the phone's own lock screen, or an app lock. The credential is sealed on the phone with an Android
Keystore key and is never sent off the phone, shown or typed anywhere but onto its own lock. The computer only vouches
that a registered fingerprint just matched; it never learns the credential. Off by default; the user turns it on and
enrols their lock. This is the sideloaded build's feature, not a Play build's.

```json
S→K {"t":"unlock_state","locked":true,"allowed":true,"enrolled":true,"ready":true,"nonce":"<base64, 16 bytes>"}
K→S {"t":"unlock_request","id":"3f1c…","pk":"<base64, 65 bytes>","sig":"<base64, DER ECDSA-SHA256>"}
S→K {"t":"unlock_result","id":"3f1c…","ok":true}
```

- Caps: the phone advertises `unlock_target`; a computer advertises `unlock_source` only where it can check a registered
  fingerprint (macOS: Touch ID set up). The computer evaluates its owner's fingerprint — biometrics only, no password
  fallback and no Apple Watch — and sends `unlock_request` only right after a match.
- `unlock_state` (phone → `unlock_source` peers): on `ready` and on change (screen on/off/unlock, and every 3 s while
  such a peer is connected). `locked` = there is something to open: the lock screen is showing / the screen is off, **or**
  an app lock is in front; `allowed` = the "Unlock with Touch ID" switch (off by default); `enrolled` = a credential is
  enrolled for whatever is locked now; `ready` = `allowed` and the phone can open it (enrolled, or a non-secure lock).
  `what` (optional) = which lock: `"app"` (an app lock in front of an open phone), `"screen"` (the lock screen, lit),
  `"off"` (the screen is dark); absent when nothing is locked. Sent the moment an app lock comes forward or goes away.
  `nonce` (optional, present when `locked` is `true`) = 16 random bytes encoded as base64, rotated whenever the phone
  enters a locked state and immediately after every `unlock_request` (prevents replays without adding a round-trip).
  `bt_name` may be present but is unused.
- `unlock_request` carries no target: the phone decides from what is on screen. Its own lock screen takes priority; else
  an app lock in front; else there is nothing to do. It wakes the screen, reveals the credential view (an accessibility
  swipe-up brings up the keyguard bouncer where injected input cannot), reads the pattern grid / PIN pad / password field
  live from the window tree, and replays the enrolled credential (a stroke through the pattern's dots, taps on the PIN
  keys, or typed text). For an app lock it first switches from face/fingerprint to the password entry.
- **Hardware biometric proof (optional, Secure Enclave):** peers with a hardware Secure Enclave (macOS Touch ID / iOS
  Face ID & Touch ID) hold a non-exportable P-256 key gated by `.biometryCurrentSet` + `.privateKeyUsage` and include two
  optional fields in `unlock_request` whenever the phone sent a `nonce`:
  - `pk`: 65-byte uncompressed ANSI X9.63 P-256 public key (`0x04 ‖ X ‖ Y`), base64.
  - `sig`: ASN.1 DER ECDSA-SHA256 signature over the UTF-8 string `"airbridge-unlock|" + id + "|" + nonce`, base64.
  Once a peer presents a valid proof, the phone **pins** `pk` for that `peerId` and requires a valid signature from that
  pinned key over the current `nonce` on every subsequent `unlock_request` from that peer (rejecting missing, replayed,
  tampered, or mismatched-key requests with `reason:"bad_proof"`). Unpairing/forgetting the peer or re-enrolling/clearing
  the phone's lock clears the pin. Peers without a Secure Enclave (Windows Hello, Linux fprintd, non-SE Macs, older
  builds) omit `pk` and `sig` and continue working seamlessly as long as no key is pinned for that `peerId`.
- Calibration: the phone learns its own lock by watching the user open it once (which buttons lead to the credential
  entry, the app-lock host package), so replay adapts across Android skins without the credential ever being read.
- `unlock_result.reason`: `not_allowed` (switch off), `needs_enroll` / `needs_enroll_app` (nothing enrolled for the lock
  that is up), `bad_proof` (missing/invalid Secure Enclave signature, replayed/stale nonce, or key differs from the
  pinned key for this peer), `rejected` (the credential was entered but the lock refused it — e.g. the user changed it),
  `replay_failed`, `service_off` (the accessibility service is off), `already_open`, `failed`. On `ok` the lock is open.
- The computer side only offers Touch ID when the phone is locked and set up, offers it the moment the cursor crosses onto
  a locked device (no menu), its own cursor or one passing on through it (§8.6), and again, with the cursor already on
  the phone (or its screen on show), when `what` turns to `"app"` or `"screen"` (a locked app opened, the lock screen lit),
  never for `"off"`, and backs off after a failed read so it can never push the computer's own Touch ID — which
  macOS shares across the whole system — into a lockout. A wet-finger or lockout is reported to the user in words.


## 17. Waking an iPhone over Bluetooth

iOS suspends an app seconds after it leaves the screen, and its sockets with it. A Bluetooth subscription survives that: iOS
starts the app for about ten seconds when a subscribed characteristic changes. A computer that has an iPhone among its paired
devices runs this GATT service and advertises its UUID; the iPhone (switch "Reach this iPhone when AirBridge is closed", off
by default) scans for it, connects and stays subscribed.

| UUID | Properties | Value |
|---|---|---|
| `A17B0017-6E0B-4B52-9C1E-5D2A61B0E001` | service | |
| `…E002` | read | the computer's tag |
| `…E003` | write | the iPhone's tag, written right after connecting |
| `…E004` | notify | one byte, changed whenever something is waiting |

- A **tag** is the first 16 bytes of SHA-256(`"airbridge-wake|"` + device id). The iPhone leaves a computer whose tag matches
  none of its paired devices and doesn't connect to it again; a computer ignores an unknown phone tag.
- Nothing else goes over Bluetooth. A signal carries no content and proves nothing: the iPhone just connects over Wi-Fi with
  the usual handshake (§3), so a forged one costs it a moment of battery and no more.
- The computer holds for an iPhone that is not connected: the newest `clip` (only the last one), files the user sent to it, and which
  notifications arrived meanwhile (posted with `alert` when it connects). It signals at most every 5 s and hands these over
  after the iPhone's session is ready.
- Before iOS suspends it the iPhone closes its sessions with `bye` reason `sleep`, so the computer knows at once and holds things
  instead of sending them into a connection that no longer answers.

### 17.1 The iPhone's own notifications and calls (Linux and Windows)

iOS never lets an app read other apps' notifications or see who is calling, but it gives both to Bluetooth accessories
through the Apple Notification Center Service (ANCS). A computer that runs the service above uses the connection the iPhone
already holds to it: after the user turns on "iPhone notifications and calls" there, it pairs (iOS asks "Pair?", then whether to allow
notifications), subscribes to ANCS and turns what it says into the §13 messages of a source called `<iPhone's id>/bt`. They
never leave that computer.

- Every notification becomes `notif_post` (`key` = `i<uid>`; the app's display name is asked for once per app; `alert` false for ones
  flagged silent or already there). Its positive action becomes `acts[0]`, its negative one is what `notif_dismiss` presses. No replies:
  ANCS has none.
- An incoming call becomes `call_state` `ringing` with the caller as iOS shows it; `answer` and `decline` press its two
  buttons. The sound stays on the iPhone, unless the computer is also its hands-free unit (§13.4).
- Anything from AirBridge's own iPhone app is dropped: it came from another device in the first place.
- macOS hides ANCS from apps, so a Mac can't do this.

