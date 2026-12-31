#!/usr/bin/env python3
"""Stateful mock of an AirBridge v2 Headless Core API.

Supports both:
  1. Direct v2 protocol demo:
       python3 api/mock_bridge.py
  2. Local adapter WebSocket server with one-time token auth (API_SPEC.md §1):
       python3 api/mock_bridge.py --serve [port] [--token <hex>] [--enable-ext-status]
     Endpoint: ws://127.0.0.1:<port>/adapter?token=<hex>
               (also accepts Authorization: Bearer <hex>)
     Zero external dependencies (Python standard library only).
"""

import argparse
import base64
import hashlib
import hmac
import json
import os
import secrets
import socketserver
import struct
import sys
import time
import urllib.parse
import uuid

import protocol_core as pc

ADAPTER_PATH = "/adapter"
WS_MAGIC_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
WS_OP_CONT = 0x0
WS_OP_TEXT = 0x1
WS_OP_BINARY = 0x2
WS_OP_CLOSE = 0x8
WS_OP_PING = 0x9
WS_OP_PONG = 0xA
MAX_WS_FRAME_BYTES = 16 * 1024 * 1024

CORE_MANAGED_TYPES = {"hello", "auth", "auth_ok", "auth_fail", "pair_start", "pair", "pair_ok", "pair_fail"}


class MockPeer:
    def __init__(self, name: str, plat: str, caps: list[str] | None = None):
        self.id = str(uuid.uuid4())
        self.name = name
        self.plat = plat
        self.caps = list(caps) if caps is not None else ["clip", "xfer"]
        self.nonce = os.urandom(16)
        self.pk = b"\x04" + os.urandom(64)

    def hello(self, paired: bool | None = None) -> dict:
        msg = {
            "t": "hello",
            "v": 2,
            "id": self.id,
            "name": self.name,
            "plat": self.plat,
            "app": "0.2.0-mock",
            "caps": self.caps,
            "nonce": pc.b64e(self.nonce),
            "pk": pc.b64e(self.pk),
        }
        if paired is not None:
            msg["paired"] = paired
        return msg


class MockBridgeSession:
    """In-memory v2 peer session state machine following docs/protocol.md v2."""

    def __init__(self, shared_key: bytes | None = None, enable_ext_status: bool = False):
        host_caps = ["clip", "xfer", "battery_sink"]
        if enable_ext_status:
            host_caps.append("ext_status")
        self.shared_key = shared_key or os.urandom(32)
        self.host = MockPeer("Mock Host", "linux", host_caps)
        self.client_hello: dict | None = None
        self.transcript: bytes | None = None
        self.ready = False
        self.last_clip: str | None = None
        self.active_transfers: dict[int, dict] = {}
        self.statuses: dict[str, dict] = {}

    def handle_message(self, msg: dict) -> dict | None:
        ok, err = pc.validate_message(msg)
        if not ok:
            return {"t": "error", "code": "invalid_message", "msg": err}

        t = msg["t"]

        if t == "hello":
            self.client_hello = msg
            c_nonce = pc.b64d(msg["nonce"])
            c_pk = pc.b64d(msg["pk"])
            self.transcript = pc.build_transcript(
                c_nonce, self.host.nonce, msg["id"], self.host.id, c_pk, self.host.pk
            )
            self.ready = False
            return self.host.hello(paired=True)

        if t == "auth":
            if not self.transcript:
                return {"t": "auth_fail", "reason": "unpaired"}
            mac = msg.get("mac", "")
            if not isinstance(mac, str) or not pc.verify_mac(self.shared_key, "auth|", self.transcript, mac):
                return {"t": "auth_fail", "reason": "bad_mac"}
            self.ready = True
            return {
                "t": "auth_ok",
                "mac": pc.compute_mac(self.shared_key, "auth_ack|", self.transcript),
            }

        if not self.ready:
            return {"t": "error", "code": "not_ready", "msg": "authenticate before sending commands"}

        return self._handle_session_command(msg)

    def handle_binary(self, frame: bytes) -> dict | None:
        """Handle inner binary frames (0x01 file chunk, 0x03 video frame)."""
        if not self.ready:
            return {"t": "error", "code": "not_ready", "msg": "authenticate before sending binary frames"}
        if not frame:
            return {"t": "error", "code": "invalid_frame", "msg": "empty binary frame"}

        kind = frame[0]
        if kind == pc.KIND_FILE_CHUNK:
            try:
                tid, _file_idx, _offset, payload = pc.decode_file_chunk(frame)
            except ValueError as exc:
                return {"t": "error", "code": "invalid_frame", "msg": str(exc)}
            xfer = self.active_transfers.get(tid)
            if xfer is None:
                return {"t": "xfer_cancel", "id": tid, "dir": "in", "reason": "error"}
            xfer["received"] += len(payload)
            return {"t": "xfer_ack", "id": tid, "received": xfer["received"]}

        if kind == pc.KIND_VIDEO_FRAME:
            try:
                pc.decode_video_frame(frame)
            except ValueError as exc:
                return {"t": "error", "code": "invalid_frame", "msg": str(exc)}
            return None

        return {"t": "error", "code": "invalid_frame", "msg": f"unsupported binary frame kind: 0x{kind:02x}"}

    def _handle_session_command(self, msg: dict) -> dict | None:
        t = msg["t"]

        if t == "ping":
            return {"t": "pong", "ts": msg.get("ts", int(time.time() * 1000))}

        if t == "clip":
            self.last_clip = msg["text"]
            return None

        if t == "clip_request":
            if self.last_clip is not None:
                return {"t": "clip", "kind": "text", "text": self.last_clip, "ts": int(time.time() * 1000)}
            return None

        if t == "xfer_offer":
            tid = msg["id"]
            self.active_transfers[tid] = {
                "files": msg["files"],
                "total": msg.get("total", 0),
                "received": 0,
                "done": False,
            }
            return {"t": "xfer_accept", "id": tid, "window": pc.DEFAULT_XFER_WINDOW}

        if t == "xfer_done":
            tid = msg.get("id")
            if tid not in self.active_transfers:
                return {"t": "xfer_cancel", "id": tid, "dir": "in", "reason": "error"}
            xfer = self.active_transfers.pop(tid)
            saved = [f.get("name", "file") for f in xfer["files"]]
            return {"t": "xfer_complete", "id": tid, "ok": True, "saved": saved}

        # Proposed extension (not yet in docs/protocol.md v2; see API_SPEC.md §5).
        # Ignored unless the host explicitly advertises "ext_status".
        if t == "status_update":
            if "ext_status" not in self.host.caps:
                return None
            self.statuses[msg["app_id"]] = {
                "label": msg["label"],
                "level": msg["level"],
                "ttl": msg["ttl"],
                "ts": int(time.time() * 1000),
            }
            return None

        if t == "status_clear":
            if "ext_status" not in self.host.caps:
                return None
            self.statuses.pop(msg["app_id"], None)
            return None

        if t == "bye":
            self.ready = False
            return {"t": "bye", "reason": "user"}

        # Unknown message types are ignored (protocol.md design rule 1)
        return None


class MockAdapterSession(MockBridgeSession):
    """Adapter-facing session behind the local token-authenticated WebSocket.

    The core owns peer-to-peer hello/auth/pair and wire encryption (0x02), so
    adapters never run hello/auth over /adapter.
    """

    def __init__(self, enable_ext_status: bool = False):
        super().__init__(enable_ext_status=enable_ext_status)
        self.ready = True

    def handle_message(self, msg: dict) -> dict | None:
        ok, err = pc.validate_message(msg)
        if not ok:
            return {"t": "error", "code": "invalid_message", "msg": err}
        if msg["t"] in CORE_MANAGED_TYPES:
            return {
                "t": "error",
                "code": "core_managed",
                "msg": f"'{msg['t']}' is handled by the core, not over /adapter",
            }
        return self._handle_session_command(msg)


def _recv_exact(rfile, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = rfile.read(n - len(buf))
        if not chunk:
            raise EOFError("unexpected end of stream")
        buf.extend(chunk)
    return bytes(buf)


def _ws_read_frame(rfile) -> tuple[int, bytes] | None:
    """Read a single RFC 6455 frame from a client. Returns (opcode, payload) or None on EOF."""
    try:
        header = _recv_exact(rfile, 2)
    except EOFError:
        return None
    b0, b1 = header[0], header[1]
    opcode = b0 & 0x0F
    masked = bool(b1 & 0x80)
    length = b1 & 0x7F
    if length == 126:
        length = struct.unpack(">H", _recv_exact(rfile, 2))[0]
    elif length == 127:
        length = struct.unpack(">Q", _recv_exact(rfile, 8))[0]
    if length > MAX_WS_FRAME_BYTES:
        raise ValueError(f"WebSocket frame too large: {length}")
    mask_key = _recv_exact(rfile, 4) if masked else b""
    payload = _recv_exact(rfile, length) if length else b""
    if masked:
        payload = bytes(b ^ mask_key[i & 3] for i, b in enumerate(payload))
    return opcode, payload


def _ws_send_frame(wfile, opcode: int, payload: bytes = b"") -> None:
    """Send an unmasked RFC 6455 frame from the server."""
    header = bytearray([0x80 | (opcode & 0x0F)])
    n = len(payload)
    if n < 126:
        header.append(n)
    elif n <= 0xFFFF:
        header.append(126)
        header.extend(struct.pack(">H", n))
    else:
        header.append(127)
        header.extend(struct.pack(">Q", n))
    wfile.write(bytes(header) + payload)
    wfile.flush()


def _send_http_error(wfile, status: int, reason: str, body: str = "") -> None:
    body_bytes = body.encode("utf-8")
    resp = (
        f"HTTP/1.1 {status} {reason}\r\n"
        f"Content-Type: text/plain; charset=utf-8\r\n"
        f"Content-Length: {len(body_bytes)}\r\n"
        f"Connection: close\r\n\r\n"
    ).encode("ascii") + body_bytes
    wfile.write(resp)
    wfile.flush()


def _extract_token(query: str, headers: dict[str, str]) -> str | None:
    params = urllib.parse.parse_qs(query)
    if "token" in params and params["token"]:
        return params["token"][0]
    auth = headers.get("authorization", "")
    if auth.lower().startswith("bearer "):
        return auth[7:].strip()
    return None


class LocalAdapterWebSocketServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(
        self,
        server_address: tuple[str, int],
        token: str,
        enable_ext_status: bool = False,
    ):
        self.token = token
        self.enable_ext_status = enable_ext_status
        super().__init__(server_address, _make_ws_handler(token, enable_ext_status))


def _make_ws_handler(expected_token: str, enable_ext_status: bool):
    class AdapterWebSocketHandler(socketserver.StreamRequestHandler):
        def _read_handshake(self) -> tuple[str, dict[str, str]] | None:
            request_line = self.rfile.readline(8192)
            if not request_line:
                return None
            parts = request_line.decode("ascii", errors="replace").strip().split(" ")
            if len(parts) < 3 or parts[0] != "GET":
                _send_http_error(self.wfile, 400, "Bad Request", "Expected GET WebSocket upgrade")
                return None
            target = parts[1]
            headers: dict[str, str] = {}
            while True:
                line = self.rfile.readline(8192)
                if not line or line in (b"\r\n", b"\n"):
                    break
                decoded = line.decode("iso-8859-1").strip()
                if ":" in decoded:
                    k, v = decoded.split(":", 1)
                    headers[k.strip().lower()] = v.strip()
            return target, headers

        def handle(self):
            hs = self._read_handshake()
            if hs is None:
                return
            target, headers = hs
            parsed = urllib.parse.urlsplit(target)
            if parsed.path != ADAPTER_PATH:
                _send_http_error(self.wfile, 404, "Not Found", f"Expected {ADAPTER_PATH}")
                return

            token = _extract_token(parsed.query, headers)
            if not token or not hmac.compare_digest(token, expected_token):
                _send_http_error(self.wfile, 401, "Unauthorized", "Missing or invalid adapter token")
                return

            ws_key = headers.get("sec-websocket-key")
            upgrade = headers.get("upgrade", "").lower()
            if not ws_key or upgrade != "websocket":
                _send_http_error(self.wfile, 400, "Bad Request", "Invalid WebSocket upgrade headers")
                return

            accept = base64.b64encode(
                hashlib.sha1((ws_key + WS_MAGIC_GUID).encode("ascii")).digest()
            ).decode("ascii")
            self.wfile.write(
                (
                    "HTTP/1.1 101 Switching Protocols\r\n"
                    "Upgrade: websocket\r\n"
                    "Connection: Upgrade\r\n"
                    f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
                ).encode("ascii")
            )
            self.wfile.flush()

            session = MockAdapterSession(enable_ext_status=enable_ext_status)
            while True:
                try:
                    frame = _ws_read_frame(self.rfile)
                except (EOFError, ValueError):
                    break
                if frame is None:
                    break
                opcode, payload = frame

                if opcode == WS_OP_CLOSE:
                    _ws_send_frame(self.wfile, WS_OP_CLOSE, payload[:2])
                    break
                if opcode == WS_OP_PING:
                    _ws_send_frame(self.wfile, WS_OP_PONG, payload)
                    continue
                if opcode == WS_OP_PONG:
                    continue

                resp: dict | None = None
                if opcode == WS_OP_TEXT:
                    try:
                        msg = json.loads(payload.decode("utf-8"))
                    except (UnicodeDecodeError, json.JSONDecodeError):
                        resp = {"t": "error", "code": "bad_json", "msg": "invalid JSON"}
                    else:
                        resp = session.handle_message(msg)
                elif opcode == WS_OP_BINARY:
                    resp = session.handle_binary(payload)
                elif opcode == WS_OP_CONT:
                    continue
                else:
                    _ws_send_frame(self.wfile, WS_OP_CLOSE, struct.pack(">H", 1003))
                    break

                if resp is not None:
                    _ws_send_frame(self.wfile, WS_OP_TEXT, json.dumps(resp).encode("utf-8"))

    return AdapterWebSocketHandler


def create_server(
    port: int = 0,
    host: str = "127.0.0.1",
    token: str | None = None,
    enable_ext_status: bool = False,
) -> LocalAdapterWebSocketServer:
    resolved_token = token or secrets.token_hex(16)
    return LocalAdapterWebSocketServer(
        (host, port),
        token=resolved_token,
        enable_ext_status=enable_ext_status,
    )


def serve(
    port: int = 0,
    host: str = "127.0.0.1",
    token: str | None = None,
    enable_ext_status: bool = False,
):
    server = create_server(
        port=port,
        host=host,
        token=token,
        enable_ext_status=enable_ext_status,
    )
    bound_host, bound_port = server.server_address
    print(f"AirBridge mock adapter WebSocket listening on ws://{bound_host}:{bound_port}{ADAPTER_PATH}?token={server.token}")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


def run_demo():
    key = os.urandom(32)
    session = MockBridgeSession(shared_key=key)
    client = MockPeer("Test Phone", "android", ["clip", "xfer"])

    c_hello = client.hello()
    h_hello = session.handle_message(c_hello)
    print("C->H", json.dumps(c_hello))
    print("H->C", json.dumps(h_hello))

    auth_mac = pc.compute_mac(key, "auth|", session.transcript)
    auth_resp = session.handle_message({"t": "auth", "mac": auth_mac})
    print("C->H", json.dumps({"t": "auth", "mac": auth_mac}))
    print("H->C", json.dumps(auth_resp))

    now_ms = int(time.time() * 1000)
    print("H->C", json.dumps(session.handle_message({"t": "ping", "ts": now_ms})))
    session.handle_message({"t": "clip", "kind": "text", "text": "hello from phone", "ts": now_ms})
    print("H->C", json.dumps(session.handle_message({"t": "clip_request"})))
    print("H->C", json.dumps(session.handle_message({
        "t": "xfer_offer", "id": 1, "files": [{"i": 0, "name": "notes.txt", "size": 12}], "total": 12
    })))
    chunk = pc.encode_file_chunk(1, 0, 0, b"hello world!")
    print("BINARY 0x01 encoded:", len(chunk), "bytes")
    print("H->C", json.dumps(session.handle_binary(chunk)))
    print("H->C", json.dumps(session.handle_message({"t": "xfer_done", "id": 1})))
    print("OK: mock v2 full session verified")


def main(argv: list[str] | None = None):
    parser = argparse.ArgumentParser(description="AirBridge v2 Headless Core API mock")
    parser.add_argument("--serve", nargs="?", const=0, type=int, metavar="PORT",
                        help="Run local WebSocket adapter server on 127.0.0.1:PORT/adapter")
    parser.add_argument("--token", default=None, help="Explicit adapter auth token (random hex if omitted)")
    parser.add_argument("--enable-ext-status", action="store_true",
                        help="Enable proposed ext_status extension (not yet in docs/protocol.md)")
    args = parser.parse_args(argv)
    if args.serve is not None:
        serve(port=args.serve, token=args.token, enable_ext_status=args.enable_ext_status)
    else:
        run_demo()


if __name__ == "__main__":
    main()
