#!/usr/bin/env python3
"""AirBridge v2 protocol primitives (stdlib only, aligned with docs/protocol.md v2)."""

import base64
import hashlib
import hmac
import struct

KIND_FILE_CHUNK = 0x01
KIND_ENVELOPE = 0x02
KIND_VIDEO_FRAME = 0x03

INNER_JSON = 0
INNER_BINARY = 1

MAX_TEXT_BYTES = 1024 * 1024
MAX_CLIP_BYTES = 512 * 1024
MAX_CHUNK_BYTES = 1024 * 1024
DEFAULT_XFER_WINDOW = 8 * 1024 * 1024

VALID_STATUS_LEVELS = {"ok", "warn", "err"}

MAX_U32 = 0xFFFFFFFF
MAX_U64 = 0xFFFFFFFFFFFFFFFF


def _is_int(value: object) -> bool:
    """Return True only for strict ints (excludes bool, which subclasses int)."""
    return isinstance(value, int) and not isinstance(value, bool)


def b64e(data: bytes) -> str:
    return base64.b64encode(data).decode("ascii")


def b64d(data: str) -> bytes:
    return base64.b64decode(data.encode("ascii"))


def build_transcript(
    c_nonce: bytes,
    h_nonce: bytes,
    client_id: str,
    host_id: str,
    c_pk: bytes,
    h_pk: bytes,
) -> bytes:
    """Build v2 handshake transcript T (protocol.md §3.2)."""
    return b"|".join(
        [
            c_nonce,
            h_nonce,
            client_id.encode("utf-8"),
            host_id.encode("utf-8"),
            c_pk,
            h_pk,
        ]
    )


def compute_mac(key: bytes, prefix: str, transcript: bytes) -> str:
    """Compute base64 HMAC-SHA256(key, prefix + transcript)."""
    digest = hmac.new(key, prefix.encode("utf-8") + transcript, hashlib.sha256).digest()
    return b64e(digest)


def verify_mac(key: bytes, prefix: str, transcript: bytes, mac_b64: str) -> bool:
    expected = compute_mac(key, prefix, transcript)
    return hmac.compare_digest(expected, mac_b64)


def derive_qr_pair_key(secret: bytes, client_id: str, host_id: str) -> bytes:
    """Derive long-term key K for mode 'qr' (protocol.md §3.3)."""
    data = f"airbridge/v2/pair|{client_id}|{host_id}".encode("utf-8")
    return hmac.new(secret, data, hashlib.sha256).digest()


def confirm_code(ecdh_z: bytes, transcript: bytes) -> str:
    """Compute 6-digit numeric comparison code (protocol.md §3.3)."""
    digest = hmac.new(ecdh_z, b"airbridge/v2/confirm|" + transcript, hashlib.sha256).digest()
    num = struct.unpack(">I", digest[:4])[0] % 1_000_000
    return f"{num:06d}"


def encode_file_chunk(xfer_id: int, file_index: int, offset: int, payload: bytes) -> bytes:
    """Pack binary kind 0x01 file chunk frame (protocol.md §6.2)."""
    if not (_is_int(xfer_id) and 0 <= xfer_id <= MAX_U32):
        raise ValueError("xfer_id must be a u32 integer")
    if not (_is_int(file_index) and 0 <= file_index <= MAX_U32):
        raise ValueError("file_index must be a u32 integer")
    if not (_is_int(offset) and 0 <= offset <= MAX_U64):
        raise ValueError("offset must be a u64 integer")
    if len(payload) > MAX_CHUNK_BYTES:
        raise ValueError(f"Chunk payload too large: {len(payload)} > {MAX_CHUNK_BYTES}")
    header = struct.pack(">BIIQ", KIND_FILE_CHUNK, xfer_id, file_index, offset)
    return header + payload


def decode_file_chunk(frame: bytes) -> tuple[int, int, int, bytes]:
    """Unpack binary kind 0x01 file chunk frame."""
    if len(frame) < 17:
        raise ValueError("File chunk frame too short")
    kind, xfer_id, file_index, offset = struct.unpack(">BIIQ", frame[:17])
    if kind != KIND_FILE_CHUNK:
        raise ValueError(f"Unexpected frame kind: 0x{kind:02x}")
    return xfer_id, file_index, offset, frame[17:]


def encode_video_frame(pts_us: int, flags: int, annex_b: bytes) -> bytes:
    """Pack binary kind 0x03 video frame (protocol.md §8.7)."""
    if not (_is_int(pts_us) and 0 <= pts_us <= MAX_U64):
        raise ValueError("pts_us must be a u64 integer")
    if not (_is_int(flags) and 0 <= flags <= 0xFF):
        raise ValueError("flags must be a u8 integer")
    header = struct.pack(">BQB", KIND_VIDEO_FRAME, pts_us, flags)
    return header + annex_b


def decode_video_frame(frame: bytes) -> tuple[int, int, bytes]:
    """Unpack binary kind 0x03 video frame."""
    if len(frame) < 10:
        raise ValueError("Video frame too short")
    kind, pts_us, flags = struct.unpack(">BQB", frame[:10])
    if kind != KIND_VIDEO_FRAME:
        raise ValueError(f"Unexpected frame kind: 0x{kind:02x}")
    return pts_us, flags, frame[10:]


def validate_message(msg: dict) -> tuple[bool, str | None]:
    """Basic structural validation for core API JSON messages."""
    if not isinstance(msg, dict):
        return False, "message must be a JSON object"
    t = msg.get("t")
    if not isinstance(t, str) or not t:
        return False, "missing or invalid 't' field"

    if t == "hello":
        v = msg.get("v")
        if not _is_int(v) or v != 2:
            return False, "hello.v must be 2"
        for field in ("id", "name", "plat", "caps", "nonce", "pk"):
            if field not in msg:
                return False, f"hello missing '{field}'"
        try:
            nonce = b64d(msg["nonce"])
            pk = b64d(msg["pk"])
        except Exception:
            return False, "hello nonce/pk must be valid base64"
        if len(nonce) != 16:
            return False, "hello.nonce must be 16 bytes"
        if len(pk) != 65 or pk[0] != 0x04:
            return False, "hello.pk must be 65-byte uncompressed P-256 point"
        return True, None

    if t == "clip":
        if msg.get("kind") != "text":
            return False, "clip.kind must be 'text'"
        text = msg.get("text")
        if not isinstance(text, str):
            return False, "clip.text must be a string"
        if len(text.encode("utf-8")) > MAX_CLIP_BYTES:
            return False, "clip.text exceeds 512 KiB"
        return True, None

    if t == "xfer_offer":
        xfer_id = msg.get("id")
        if not _is_int(xfer_id) or not (0 <= xfer_id <= MAX_U32):
            return False, "xfer_offer requires u32 integer 'id'"
        if not isinstance(msg.get("files"), list):
            return False, "xfer_offer requires list 'files'"
        return True, None

    # Proposed extension (not yet in docs/protocol.md v2; see API_SPEC.md §5)
    if t == "status_update":
        if not isinstance(msg.get("app_id"), str) or not msg["app_id"]:
            return False, "status_update requires non-empty 'app_id'"
        if not isinstance(msg.get("label"), str):
            return False, "status_update requires 'label'"
        if msg.get("level") not in VALID_STATUS_LEVELS:
            return False, f"status_update.level must be one of {sorted(VALID_STATUS_LEVELS)}"
        ttl = msg.get("ttl")
        if not _is_int(ttl) or ttl <= 0:
            return False, "status_update.ttl must be a positive integer"
        return True, None

    if t == "status_clear":
        if not isinstance(msg.get("app_id"), str) or not msg["app_id"]:
            return False, "status_clear requires non-empty 'app_id'"
        return True, None

    # Unknown message types are allowed/ignored per protocol.md design rule 1
    return True, None
