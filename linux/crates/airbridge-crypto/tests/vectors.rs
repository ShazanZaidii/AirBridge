//! The same numbers as the Windows app (docs/test-vectors/handshake.json): pairing, auth and the encrypted channel interoperate.

use airbridge_crypto::channel::{Channel, INNER_BINARY, INNER_TEXT};
use airbridge_crypto::handshake::*;
use serde_json::Value;

fn vectors() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/test-vectors/handshake.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("handshake vectors")).unwrap()
}

fn h(v: &Value, k: &str) -> Vec<u8> {
    hex::decode(v[k].as_str().unwrap_or_else(|| panic!("{k} missing"))).unwrap()
}

#[test]
fn handshake_matches_windows() {
    let v = vectors();
    let (cid, hid) = (v["client_id"].as_str().unwrap(), v["host_id"].as_str().unwrap());
    let c = Ephemeral::from_private_bytes(&h(&v, "client_d").try_into().unwrap()).unwrap();
    let hk = Ephemeral::from_private_bytes(&h(&v, "host_d").try_into().unwrap()).unwrap();
    assert_eq!(c.public_bytes().to_vec(), h(&v, "client_pk"));
    assert_eq!(hk.public_bytes().to_vec(), h(&v, "host_pk"));

    let z = c.shared_secret(&h(&v, "host_pk")).unwrap();
    assert_eq!(z.to_vec(), h(&v, "z"));
    assert_eq!(hk.shared_secret(&h(&v, "client_pk")).unwrap(), z);

    let (cn, hn) = (h(&v, "client_nonce"), h(&v, "host_nonce"));
    let t = transcript(&cn, &hn, cid, hid, &h(&v, "client_pk"), &h(&v, "host_pk"));
    assert_eq!(t, h(&v, "transcript"));
    assert_eq!(confirm_digits(&z, &t), v["confirm_digits"].as_str().unwrap());

    let kq = qr_pair_key(&h(&v, "qr_secret"), cid, hid);
    let kc = confirm_pair_key(&z, &cn, &hn, cid, hid);
    assert_eq!(kq.to_vec(), h(&v, "k_qr"));
    assert_eq!(kc.to_vec(), h(&v, "k_confirm"));
    assert_eq!(auth_mac(&kc, &t).to_vec(), h(&v, "auth_mac"));
    assert_eq!(auth_ack_mac(&kc, &t).to_vec(), h(&v, "auth_ack_mac"));
    assert_eq!(pair_proof(&kq, &t).to_vec(), h(&v, "pair_proof"));
    assert_eq!(pair_ack_proof(&kq, &t).to_vec(), h(&v, "pair_ack_proof"));

    let (c2h, h2c) = session_keys(&z, &cn, &hn, &t);
    assert_eq!(c2h.to_vec(), h(&v, "k_c2h"));
    assert_eq!(h2c.to_vec(), h(&v, "k_h2c"));
}

#[test]
fn channel_matches_windows() {
    let v = vectors();
    let (c2h, h2c): ([u8; 32], [u8; 32]) = (h(&v, "k_c2h").try_into().unwrap(), h(&v, "k_h2c").try_into().unwrap());
    let mut client = Channel::new(&c2h, &h2c);
    let mut host = Channel::new(&h2c, &c2h);
    for f in v["client_to_host_frames"].as_array().unwrap() {
        let inner = f["inner"].as_u64().unwrap() as u8;
        assert!(inner == INNER_TEXT || inner == INNER_BINARY);
        let payload = h(f, "payload");
        assert_eq!(client.seal(inner, &payload), h(f, "frame"), "same bytes as Windows");
        assert_eq!(host.open(&h(f, "frame")).unwrap(), (inner, payload), "opens what Windows sealed");
    }
}
