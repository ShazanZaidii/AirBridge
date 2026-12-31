#!/usr/bin/env python3
"""Automated unit tests for api/protocol_core.py and api/mock_bridge.py."""

import base64
import hashlib
import json
import os
import socket
import struct
import threading
import unittest

import mock_bridge as mb
import protocol_core as pc


def _ws_client_send(sock: socket.socket, opcode: int, payload: bytes = b"") -> None:
    mask = os.urandom(4)
    header = bytearray([0x80 | (opcode & 0x0F)])
    n = len(payload)
    if n < 126:
        header.append(0x80 | n)
    elif n <= 0xFFFF:
        header.append(0x80 | 126)
        header.extend(struct.pack(">H", n))
    else:
        header.append(0x80 | 127)
        header.extend(struct.pack(">Q", n))
    masked = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
    sock.sendall(bytes(header) + mask + masked)


def _ws_client_recv(rfile) -> tuple[int, bytes]:
    b0, b1 = mb._recv_exact(rfile, 2)
    opcode = b0 & 0x0F
    length = b1 & 0x7F
    if length == 126:
        length = struct.unpack(">H", mb._recv_exact(rfile, 2))[0]
    elif length == 127:
        length = struct.unpack(">Q", mb._recv_exact(rfile, 8))[0]
    payload = mb._recv_exact(rfile, length) if length else b""
    return opcode, payload


def _http_upgrade(port: int, path: str, headers: dict[str, str] | None = None):
    sock = socket.create_connection(("127.0.0.1", port), timeout=5)
    rfile = sock.makefile("rb")
    ws_key = base64.b64encode(os.urandom(16)).decode("ascii")
    req_headers = {
        "Host": f"127.0.0.1:{port}",
        "Upgrade": "websocket",
        "Connection": "Upgrade",
        "Sec-WebSocket-Key": ws_key,
        "Sec-WebSocket-Version": "13",
    }
    if headers:
        req_headers.update(headers)
    lines = [f"GET {path} HTTP/1.1"] + [f"{k}: {v}" for k, v in req_headers.items()]
    sock.sendall(("\r\n".join(lines) + "\r\n\r\n").encode("ascii"))
    status_line = rfile.readline().decode("ascii").strip()
    resp_headers: dict[str, str] = {}
    while True:
        line = rfile.readline()
        if not line or line in (b"\r\n", b"\n"):
            break
        k, v = line.decode("iso-8859-1").strip().split(":", 1)
        resp_headers[k.strip().lower()] = v.strip()
    return sock, rfile, status_line, resp_headers, ws_key


class TestProtocolCore(unittest.TestCase):
    def test_file_chunk_roundtrip(self):
        payload = b"airbridge-chunk-data"
        frame = pc.encode_file_chunk(xfer_id=7, file_index=2, offset=1024, payload=payload)
        self.assertEqual(frame[0], pc.KIND_FILE_CHUNK)
        tid, idx, off, data = pc.decode_file_chunk(frame)
        self.assertEqual((tid, idx, off, data), (7, 2, 1024, payload))

    def test_file_chunk_rejects_short_wrong_kind_and_bool(self):
        with self.assertRaises(ValueError):
            pc.decode_file_chunk(b"\x01short")
        with self.assertRaises(ValueError):
            pc.decode_file_chunk(b"\x03" + b"\x00" * 20)
        with self.assertRaises(ValueError):
            pc.encode_file_chunk(xfer_id=True, file_index=0, offset=0, payload=b"x")
        with self.assertRaises(ValueError):
            pc.encode_file_chunk(xfer_id=1, file_index=False, offset=0, payload=b"x")
        with self.assertRaises(ValueError):
            pc.encode_file_chunk(xfer_id=1, file_index=0, offset=True, payload=b"x")

    def test_video_frame_roundtrip_and_bool_rejection(self):
        nal = b"\x00\x00\x00\x01\x67"
        frame = pc.encode_video_frame(pts_us=123456, flags=0x03, annex_b=nal)
        self.assertEqual(frame[0], pc.KIND_VIDEO_FRAME)
        pts, flags, data = pc.decode_video_frame(frame)
        self.assertEqual((pts, flags, data), (123456, 0x03, nal))
        with self.assertRaises(ValueError):
            pc.encode_video_frame(pts_us=True, flags=0, annex_b=nal)
        with self.assertRaises(ValueError):
            pc.encode_video_frame(pts_us=0, flags=True, annex_b=nal)

    def test_qr_pair_key_and_confirm_code(self):
        secret = b"\x11" * 32
        k1 = pc.derive_qr_pair_key(secret, "client-1", "host-1")
        k2 = pc.derive_qr_pair_key(secret, "client-1", "host-1")
        k3 = pc.derive_qr_pair_key(secret, "client-2", "host-1")
        self.assertEqual(k1, k2)
        self.assertNotEqual(k1, k3)
        self.assertEqual(len(k1), 32)

        code = pc.confirm_code(b"\x22" * 32, b"transcript-bytes")
        self.assertEqual(len(code), 6)
        self.assertTrue(code.isdigit())

    def test_validation_rules(self):
        ok, _ = pc.validate_message({"t": "clip", "kind": "text", "text": "hi"})
        self.assertTrue(ok)
        ok, _ = pc.validate_message({"t": "clip", "kind": "text", "text": "a" * (pc.MAX_CLIP_BYTES + 1)})
        self.assertFalse(ok)
        ok, _ = pc.validate_message({"t": "xfer_offer", "id": 1, "files": []})
        self.assertTrue(ok)
        ok, _ = pc.validate_message({"t": "xfer_offer", "id": True, "files": []})
        self.assertFalse(ok)
        ok, _ = pc.validate_message({"t": "xfer_offer", "id": False, "files": []})
        self.assertFalse(ok)
        ok, _ = pc.validate_message({"t": "xfer_offer", "id": -1, "files": []})
        self.assertFalse(ok)
        ok, _ = pc.validate_message({"t": "status_update", "app_id": "wlmap", "label": "ok", "level": "ok", "ttl": 10})
        self.assertTrue(ok)
        ok, _ = pc.validate_message({"t": "status_update", "app_id": "wlmap", "label": "bool", "level": "ok", "ttl": True})
        self.assertFalse(ok)
        ok, _ = pc.validate_message({"t": "status_update", "app_id": "wlmap", "label": "bool", "level": "ok", "ttl": False})
        self.assertFalse(ok)
        ok, _ = pc.validate_message({"t": "status_update", "app_id": "wlmap", "label": "bad", "level": "critical", "ttl": 10})
        self.assertFalse(ok)
        ok, _ = pc.validate_message({"t": "unknown_future_msg", "x": 1})
        self.assertTrue(ok)


class TestMockBridgeSession(unittest.TestCase):
    def setUp(self):
        self.key = os.urandom(32)
        self.session = mb.MockBridgeSession(shared_key=self.key)
        self.client = mb.MockPeer("Test Phone", "android", ["clip", "xfer"])

    def _authenticate(self, session=None):
        s = session or self.session
        h_hello = s.handle_message(self.client.hello())
        self.assertEqual(h_hello["t"], "hello")
        self.assertTrue(h_hello["paired"])
        auth_mac = pc.compute_mac(self.key, "auth|", s.transcript)
        ack = s.handle_message({"t": "auth", "mac": auth_mac})
        self.assertEqual(ack["t"], "auth_ok")
        self.assertTrue(pc.verify_mac(self.key, "auth_ack|", s.transcript, ack["mac"]))

    def test_rejects_commands_before_auth(self):
        resp = self.session.handle_message({"t": "ping", "ts": 100})
        self.assertEqual(resp["t"], "error")
        self.assertEqual(resp["code"], "not_ready")

    def test_wrong_mac_returns_auth_fail(self):
        self.session.handle_message(self.client.hello())
        bad_mac = pc.compute_mac(os.urandom(32), "auth|", self.session.transcript)
        resp = self.session.handle_message({"t": "auth", "mac": bad_mac})
        self.assertEqual(resp, {"t": "auth_fail", "reason": "bad_mac"})
        self.assertFalse(self.session.ready)

    def test_ext_status_ignored_unless_opted_in(self):
        self._authenticate()
        self.assertNotIn("ext_status", self.session.host.caps)
        self.assertIsNone(self.session.handle_message({
            "t": "status_update", "app_id": "wlmap", "label": "LTE weak", "level": "warn", "ttl": 30
        }))
        self.assertNotIn("wlmap", self.session.statuses)

        opt_in = mb.MockBridgeSession(shared_key=self.key, enable_ext_status=True)
        self._authenticate(opt_in)
        self.assertIn("ext_status", opt_in.host.caps)
        self.assertIsNone(opt_in.handle_message({
            "t": "status_update", "app_id": "wlmap", "label": "LTE weak", "level": "warn", "ttl": 30
        }))
        self.assertIn("wlmap", opt_in.statuses)
        self.assertIsNone(opt_in.handle_message({"t": "status_clear", "app_id": "wlmap"}))
        self.assertNotIn("wlmap", opt_in.statuses)

    def test_full_authenticated_flow(self):
        self._authenticate()

        # ping/pong
        pong = self.session.handle_message({"t": "ping", "ts": 1762070400000})
        self.assertEqual(pong, {"t": "pong", "ts": 1762070400000})

        # clipboard
        self.assertIsNone(self.session.handle_message({"t": "clip", "kind": "text", "text": "hello"}))
        clip = self.session.handle_message({"t": "clip_request"})
        self.assertEqual(clip["text"], "hello")

        # file transfer lifecycle + binary chunk ack
        acc = self.session.handle_message({
            "t": "xfer_offer", "id": 1, "files": [{"i": 0, "name": "notes.txt", "size": 5}], "total": 5
        })
        self.assertEqual(acc["t"], "xfer_accept")
        ack = self.session.handle_binary(pc.encode_file_chunk(1, 0, 0, b"hello"))
        self.assertEqual(ack, {"t": "xfer_ack", "id": 1, "received": 5})
        done = self.session.handle_message({"t": "xfer_done", "id": 1})
        self.assertEqual(done, {"t": "xfer_complete", "id": 1, "ok": True, "saved": ["notes.txt"]})

        # unknown message ignored
        self.assertIsNone(self.session.handle_message({"t": "some_future_event"}))

        # bye
        bye = self.session.handle_message({"t": "bye", "reason": "user"})
        self.assertEqual(bye["t"], "bye")
        self.assertFalse(self.session.ready)


class TestLocalAdapterWebSocketServer(unittest.TestCase):
    def setUp(self):
        self.server = mb.create_server(port=0, token="deadbeef01234567")
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=2)

    def test_rejects_missing_or_invalid_token_and_wrong_path(self):
        for path, headers, expected in [
            ("/adapter", None, "401"),
            ("/adapter?token=wrong", None, "401"),
            ("/wrong?token=deadbeef01234567", None, "404"),
        ]:
            sock, rfile, status, _, _ = _http_upgrade(self.port, path, headers)
            try:
                self.assertIn(expected, status, f"path={path} got {status}")
            finally:
                rfile.close()
                sock.close()

    def test_accepts_bearer_header_token(self):
        sock, rfile, status, resp_headers, ws_key = _http_upgrade(
            self.port, "/adapter", {"Authorization": "Bearer deadbeef01234567"}
        )
        try:
            self.assertIn("101", status)
            expected_accept = base64.b64encode(
                hashlib.sha1((ws_key + mb.WS_MAGIC_GUID).encode("ascii")).digest()
            ).decode("ascii")
            self.assertEqual(resp_headers.get("sec-websocket-accept"), expected_accept)
        finally:
            _ws_client_send(sock, mb.WS_OP_CLOSE, struct.pack(">H", 1000))
            rfile.close()
            sock.close()

    def test_adapter_flow_without_hello_auth(self):
        sock, rfile, status, _, _ = _http_upgrade(self.port, "/adapter?token=deadbeef01234567")
        try:
            self.assertIn("101", status)

            # ping/pong control frame
            _ws_client_send(sock, mb.WS_OP_PING, b"hi")
            op, payload = _ws_client_recv(rfile)
            self.assertEqual((op, payload), (mb.WS_OP_PONG, b"hi"))

            # core-managed handshake messages rejected on /adapter
            _ws_client_send(sock, mb.WS_OP_TEXT, json.dumps({"t": "auth", "mac": "abc"}).encode("utf-8"))
            op, payload = _ws_client_recv(rfile)
            self.assertEqual(op, mb.WS_OP_TEXT)
            self.assertEqual(json.loads(payload)["code"], "core_managed")

            # adapter sends JSON commands directly without hello/auth
            _ws_client_send(sock, mb.WS_OP_TEXT, json.dumps({"t": "ping", "ts": 42}).encode("utf-8"))
            op, payload = _ws_client_recv(rfile)
            self.assertEqual(json.loads(payload), {"t": "pong", "ts": 42})

            _ws_client_send(sock, mb.WS_OP_TEXT, json.dumps({
                "t": "clip", "kind": "text", "text": "from-adapter"
            }).encode("utf-8"))
            _ws_client_send(sock, mb.WS_OP_TEXT, json.dumps({"t": "clip_request"}).encode("utf-8"))
            _, payload = _ws_client_recv(rfile)
            self.assertEqual(json.loads(payload)["text"], "from-adapter")

            # file offer + binary 0x01 chunk -> xfer_ack + xfer_done -> xfer_complete
            _ws_client_send(sock, mb.WS_OP_TEXT, json.dumps({
                "t": "xfer_offer", "id": 9, "files": [{"i": 0, "name": "a.bin", "size": 4}], "total": 4
            }).encode("utf-8"))
            _, payload = _ws_client_recv(rfile)
            self.assertEqual(json.loads(payload)["t"], "xfer_accept")

            _ws_client_send(sock, mb.WS_OP_BINARY, pc.encode_file_chunk(9, 0, 0, b"1234"))
            _, payload = _ws_client_recv(rfile)
            self.assertEqual(json.loads(payload), {"t": "xfer_ack", "id": 9, "received": 4})

            _ws_client_send(sock, mb.WS_OP_TEXT, json.dumps({"t": "xfer_done", "id": 9}).encode("utf-8"))
            _, payload = _ws_client_recv(rfile)
            self.assertEqual(json.loads(payload), {"t": "xfer_complete", "id": 9, "ok": True, "saved": ["a.bin"]})

            # bool id rejected
            _ws_client_send(sock, mb.WS_OP_TEXT, json.dumps({
                "t": "xfer_offer", "id": True, "files": []
            }).encode("utf-8"))
            _, payload = _ws_client_recv(rfile)
            self.assertEqual(json.loads(payload)["code"], "invalid_message")

            # close handshake
            _ws_client_send(sock, mb.WS_OP_CLOSE, struct.pack(">H", 1000))
            op, _ = _ws_client_recv(rfile)
            self.assertEqual(op, mb.WS_OP_CLOSE)
        finally:
            rfile.close()
            sock.close()


if __name__ == "__main__":
    unittest.main()
