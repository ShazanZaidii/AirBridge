# api (Draft v0.2)

Complete draft of a headless Core API boundary for AirBridge, aligned with `docs/protocol.md` v2.
Zero external dependencies (Python standard library only).

## Contents

- `API_SPEC.md` — full contract: local WebSocket transport + token auth, binary frame formats (`0x01`, `0x02`, `0x03`), `protocol.md` v2 control messages, proposed `ext_status` draft extension, and MPL-2.0 licensing note.
- `protocol_core.py` — reusable v2 protocol primitives (transcript builder, HMAC-SHA256, QR pair key & 6-digit confirm code, binary frame encoders/decoders, strict message validator).
- `mock_bridge.py` — stateful v2 peer mock (`MockBridgeSession`) for demo mode, plus an adapter-facing local WebSocket server (`--serve`) with one-time token auth (`?token=<hex>` or `Authorization: Bearer <token>`).
- `test_mock_bridge.py` — automated `unittest` suite covering binary frames, crypto helpers, strict validation (including `bool` rejection), auth failures, proposed `ext_status` capability gating, and loopback WebSocket adapter flow.

## Run

```bash
python3 api/mock_bridge.py
python3 api/mock_bridge.py --serve 47690
python3 api/mock_bridge.py --serve 47690 --token <hex> --enable-ext-status
python3 -m unittest discover -s api -p "test_*.py" -v
```
