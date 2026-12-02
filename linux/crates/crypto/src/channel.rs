//! §3.6: after `ready` every message is one binary frame
//! `0x02 | u64 seq | AES-256-GCM(key, nonce = 0⁴ ‖ seq, aad = bytes 0..9, innerKind | payload)`.

use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};

use thiserror::Error;

pub const KIND_ENVELOPE: u8 = 0x02;
pub const HEADER: usize = 9;
pub const TAG: usize = 16;
/// Bytes an envelope adds around a payload.
pub const OVERHEAD: usize = HEADER + 1 + TAG;
/// `innerKind`: a JSON text message, or a binary frame with its own kind byte.
pub const INNER_TEXT: u8 = 0;
pub const INNER_BINARY: u8 = 1;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OpenError {
    #[error("not an envelope")]
    Malformed,
    #[error("sequence {got} where {want} was expected")]
    BadSeq { got: u64, want: u64 },
    #[error("authentication failed")]
    BadTag,
}

/// One direction pair of a session: seals what we send, opens what we receive, each with its own counter.
pub struct Channel {
    send: Aes256Gcm,
    recv: Aes256Gcm,
    send_seq: u64,
    recv_seq: u64,
}

fn nonce(seq: u64) -> Nonce<aes_gcm::aes::cipher::consts::U12> {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&seq.to_be_bytes());
    n.into()
}

impl Channel {
    /// The client sends with `k_c2h` and receives with `k_h2c`; the host the other way round.
    pub fn new(send_key: &[u8; 32], recv_key: &[u8; 32]) -> Channel {
        Channel {
            send: Aes256Gcm::new_from_slice(send_key).expect("32-byte key"),
            recv: Aes256Gcm::new_from_slice(recv_key).expect("32-byte key"),
            send_seq: 0,
            recv_seq: 0,
        }
    }

    pub fn seal(&mut self, inner: u8, payload: &[u8]) -> Vec<u8> {
        let seq = self.send_seq;
        self.send_seq += 1;
        let mut frame = Vec::with_capacity(OVERHEAD + payload.len());
        frame.push(KIND_ENVELOPE);
        frame.extend_from_slice(&seq.to_be_bytes());
        let mut body = Vec::with_capacity(1 + payload.len() + TAG);
        body.push(inner);
        body.extend_from_slice(payload);
        self.send.encrypt_in_place(&nonce(seq), &frame[..HEADER], &mut body).expect("AES-GCM sealing can't fail");
        frame.extend_from_slice(&body);
        frame
    }

    /// `(innerKind, payload)`. Any error means the session must close (replay, reorder, tampering).
    pub fn open(&mut self, frame: &[u8]) -> Result<(u8, Vec<u8>), OpenError> {
        if frame.len() < OVERHEAD || frame[0] != KIND_ENVELOPE {
            return Err(OpenError::Malformed);
        }
        let seq = u64::from_be_bytes(frame[1..HEADER].try_into().unwrap());
        if seq != self.recv_seq {
            return Err(OpenError::BadSeq { got: seq, want: self.recv_seq });
        }
        let mut body = frame[HEADER..].to_vec();
        self.recv.decrypt_in_place(&nonce(seq), &frame[..HEADER], &mut body).map_err(|_| OpenError::BadTag)?;
        self.recv_seq += 1;
        let inner = body[0];
        body.remove(0);
        Ok((inner, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Channel, Channel) {
        let (a, b) = ([1u8; 32], [2u8; 32]);
        (Channel::new(&a, &b), Channel::new(&b, &a))
    }

    #[test]
    fn round_trip_in_order() {
        let (mut c, mut h) = pair();
        for i in 0..3u8 {
            let f = c.seal(INNER_TEXT, &[i; 5]);
            assert_eq!(f.len(), OVERHEAD + 5);
            assert_eq!(h.open(&f), Ok((INNER_TEXT, vec![i; 5])));
        }
    }

    #[test]
    fn replay_and_reorder_are_refused() {
        let (mut c, mut h) = pair();
        let f0 = c.seal(INNER_TEXT, b"a");
        let f1 = c.seal(INNER_TEXT, b"b");
        assert_eq!(h.open(&f1), Err(OpenError::BadSeq { got: 1, want: 0 }));
        assert!(h.open(&f0).is_ok());
        assert_eq!(h.open(&f0), Err(OpenError::BadSeq { got: 0, want: 1 }));
    }

    #[test]
    fn tampering_is_refused() {
        let (mut c, mut h) = pair();
        let mut f = c.seal(INNER_BINARY, b"payload");
        let last = f.len() - 1;
        f[last] ^= 1;
        assert_eq!(h.open(&f), Err(OpenError::BadTag));
        assert_eq!(h.open(&[0x01; 40]), Err(OpenError::Malformed));
    }
}
