//! A client and a host run the whole handshake against each other in memory.

use session::*;
use serde_json::Value;

fn me(id: &str, plat: &str) -> Identity {
    Identity { id: id.into(), name: format!("{plat} device"), plat: plat.into(), app: "3.3.0".into(), caps: vec!["clip".into(), "xfer".into()], screen: None, hw: None }
}

fn sends(steps: &[Step]) -> Vec<Value> {
    steps.iter().filter_map(|s| if let Step::Send(v) = s { Some(v.clone()) } else { None }).collect()
}
fn digits(steps: &[Step]) -> Option<String> {
    steps.iter().find_map(|s| if let Step::ShowDigits { digits, .. } = s { Some(digits.clone()) } else { None })
}
fn ready(steps: Vec<Step>) -> Option<Box<Ready>> {
    steps.into_iter().find_map(|s| if let Step::Ready(r) = s { Some(r) } else { None })
}
fn failed(steps: &[Step]) -> Option<Fail> {
    steps.iter().find_map(|s| if let Step::Failed(f) = s { Some(f.clone()) } else { None })
}

/// Hello both ways; returns what the client sent after the host's hello.
fn hellos(c: &mut Client, h: &mut Host, keys: &dyn Fn(&str) -> Option<[u8; 32]>) -> Vec<Step> {
    let hello_c = sends(&c.start()).remove(0);
    let hello_h = sends(&h.on_message(&hello_c, keys)).remove(0);
    c.on_message(&hello_h)
}

fn check_channel(mut a: Box<Ready>, mut b: Box<Ready>) {
    let f = a.channel.seal(0, b"{\"t\":\"ping\"}");
    assert_eq!(b.channel.open(&f).unwrap().1, b"{\"t\":\"ping\"}");
    let g = b.channel.seal(0, b"pong");
    assert_eq!(a.channel.open(&g).unwrap().1, b"pong");
}

#[test]
fn qr_pairing_then_auth() {
    let secret = [9u8; 32];
    let none = |_: &str| None;
    let mut c = Client::new(me("c", "android"), None, ClientPairing::Qr(secret));
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: Some(secret), confirm: true });
    let pair = sends(&hellos(&mut c, &mut h, &none)).remove(0);
    assert_eq!(pair["t"], "pair");
    let host_steps = h.on_message(&pair, none);
    let ok = sends(&host_steps).remove(0);
    assert_eq!(ok["t"], "pair_ok");
    let hr = ready(host_steps).expect("host ready");
    let cr = ready(c.on_message(&ok)).expect("client ready");
    assert_eq!(hr.new_key, cr.new_key, "both store the same key");
    assert_eq!(cr.peer.plat, "linux");
    let key = cr.new_key.unwrap();
    check_channel(cr, hr);

    // Next time: auth with the stored key.
    let keys = move |id: &str| (id == "c").then_some(key);
    let mut c = Client::new(me("c", "android"), Some(key), ClientPairing::Confirm);
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: None, confirm: false });
    let auth = sends(&hellos(&mut c, &mut h, &keys)).remove(0);
    assert_eq!(auth["t"], "auth");
    let host_steps = h.on_message(&auth, keys);
    let ok = sends(&host_steps).remove(0);
    let hr = ready(host_steps).expect("host ready");
    let cr = ready(c.on_message(&ok)).expect("client ready");
    assert!(cr.new_key.is_none() && hr.new_key.is_none());
    check_channel(cr, hr);
}

#[test]
fn confirm_pairing_both_accept() {
    let none = |_: &str| None;
    let mut c = Client::new(me("c", "macos"), None, ClientPairing::Confirm);
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: None, confirm: true });
    let after = hellos(&mut c, &mut h, &none);
    let client_digits = digits(&after).unwrap();
    let start = sends(&after).remove(0);
    assert_eq!(start["t"], "pair_start");
    let host_steps = h.on_message(&start, none);
    assert_eq!(digits(&host_steps).unwrap(), client_digits, "both show the same 6 digits");
    assert!(h.awaiting_user());
    // Host's user accepts first, then the client's proof arrives.
    assert!(h.decide(true).is_empty());
    let pair = sends(&c.decide(true)).remove(0);
    let host_steps = h.on_message(&pair, none);
    let ok = sends(&host_steps).remove(0);
    let hr = ready(host_steps).unwrap();
    let cr = ready(c.on_message(&ok)).unwrap();
    assert_eq!(hr.new_key, cr.new_key);
    check_channel(cr, hr);
}

#[test]
fn confirm_rejected_on_the_host() {
    let none = |_: &str| None;
    let mut c = Client::new(me("c", "windows"), None, ClientPairing::Confirm);
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: None, confirm: true });
    let start = sends(&hellos(&mut c, &mut h, &none)).remove(0);
    h.on_message(&start, none);
    let steps = h.decide(false);
    assert_eq!(sends(&steps)[0]["reason"], "rejected");
    assert_eq!(failed(&c.on_message(&sends(&steps)[0])), Some(Fail::Refused("rejected".into())));
}

#[test]
fn wrong_qr_secret_and_wrong_key_fail() {
    let none = |_: &str| None;
    let mut c = Client::new(me("c", "android"), None, ClientPairing::Qr([1; 32]));
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: Some([2; 32]), confirm: true });
    let pair = sends(&hellos(&mut c, &mut h, &none)).remove(0);
    let steps = h.on_message(&pair, none);
    assert_eq!(sends(&steps)[0], serde_json::json!({"t":"pair_fail","reason":"bad_proof"}));

    let keys = |id: &str| (id == "c").then_some([5u8; 32]);
    let mut c = Client::new(me("c", "android"), Some([6; 32]), ClientPairing::Confirm);
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: None, confirm: false });
    let auth = sends(&hellos(&mut c, &mut h, &keys)).remove(0);
    let steps = h.on_message(&auth, keys);
    assert_eq!(sends(&steps)[0]["reason"], "bad_mac");
    assert_eq!(failed(&c.on_message(&sends(&steps)[0])), Some(Fail::Refused("bad_mac".into())), "the client then forgets its key");
}

#[test]
fn bad_hellos() {
    let none = |_: &str| None;
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: None, confirm: true });
    let steps = h.on_message(&serde_json::json!({"t":"hello","v":1,"id":"x","nonce":"AAAAAAAAAAA=","pk":"AA=="}), none);
    assert_eq!(sends(&steps)[0]["reason"], "version");
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: None, confirm: true });
    let steps = h.on_message(&serde_json::json!({"t":"hello","v":2,"id":"x","nonce":"AAAAAAAAAAA=","pk":"BAAA"}), none);
    assert_eq!(sends(&steps)[0]["reason"], "bad_hello", "a key that isn't on the curve");
    let mut h = Host::new(me("h", "linux"), HostPairing { qr_secret: None, confirm: false });
    let mut c = Client::new(me("c", "macos"), None, ClientPairing::Confirm);
    let start = sends(&hellos(&mut c, &mut h, &none)).remove(0);
    assert_eq!(sends(&h.on_message(&start, none))[0]["reason"], "not_pairing");
}
