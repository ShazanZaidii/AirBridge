//! §3.1–§3.3 and the key schedule of §3.6.

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::ecdh::EphemeralSecret;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// This connection's ephemeral key pair (`hello.pk`). Never reused across connections.
pub struct Ephemeral {
    secret: Secret,
    public: [u8; 65],
}

enum Secret {
    Fresh(EphemeralSecret),
    /// Only for reproducing test vectors.
    Fixed(SecretKey),
}

impl Ephemeral {
    pub fn generate() -> Ephemeral {
        let s = EphemeralSecret::random(&mut rand::rngs::OsRng);
        let public = encode(&s.public_key());
        Ephemeral { secret: Secret::Fresh(s), public }
    }

    /// A key from fixed private bytes (tests only: never use outside test vectors).
    pub fn from_private_bytes(d: &[u8; 32]) -> Option<Ephemeral> {
        let sk = SecretKey::from_slice(d).ok()?;
        let public = encode(&sk.public_key());
        Some(Ephemeral { secret: Secret::Fixed(sk), public })
    }

    /// X9.63 uncompressed `0x04 ‖ X ‖ Y`.
    pub fn public_bytes(&self) -> [u8; 65] {
        self.public
    }

    /// `Z`: the x-coordinate of ECDH with the peer's `pk`; `None` if the peer's key isn't a valid point.
    pub fn shared_secret(&self, peer_pk: &[u8]) -> Option<[u8; 32]> {
        let peer = parse_public(peer_pk)?;
        let z = match &self.secret {
            Secret::Fresh(s) => s.diffie_hellman(&peer),
            Secret::Fixed(sk) => p256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), peer.as_affine()),
        };
        let mut out = [0u8; 32];
        out.copy_from_slice(&z.raw_secret_bytes()[..]);
        Some(out)
    }
}

fn encode(pk: &PublicKey) -> [u8; 65] {
    pk.to_encoded_point(false).as_bytes().try_into().expect("uncompressed P-256 point is 65 bytes")
}

/// A `hello.pk`: exactly 65 bytes, uncompressed, on the curve.
pub fn parse_public(pk: &[u8]) -> Option<PublicKey> {
    if pk.len() != 65 || pk[0] != 0x04 {
        return None;
    }
    PublicKey::from_sec1_bytes(pk).ok()
}

/// `T = cNonce | "|" | hNonce | "|" | clientId | "|" | hostId | "|" | cPk | "|" | hPk`.
pub fn transcript(c_nonce: &[u8], h_nonce: &[u8], client_id: &str, host_id: &str, c_pk: &[u8], h_pk: &[u8]) -> Vec<u8> {
    let mut t = Vec::with_capacity(c_nonce.len() + h_nonce.len() + client_id.len() + host_id.len() + 135);
    for (i, part) in [c_nonce, h_nonce, client_id.as_bytes(), host_id.as_bytes(), c_pk, h_pk].iter().enumerate() {
        if i > 0 {
            t.push(b'|');
        }
        t.extend_from_slice(part);
    }
    t
}

pub fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut m = HmacSha256::new_from_slice(key).expect("HMAC takes any key length");
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().into()
}

/// Constant-time comparison of a received MAC.
pub fn mac_equals(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn hkdf<const N: usize>(ikm: &[u8], salt: &[u8], info: &[&[u8]]) -> [u8; N] {
    let h = Hkdf::<Sha256>::new(Some(salt), ikm);
    let info: Vec<u8> = info.concat();
    let mut out = [0u8; N];
    h.expand(&info, &mut out).expect("HKDF output length is small");
    out
}

/// Mode `qr`: `K = HMAC(S, "airbridge/v2/pair|" | clientId | "|" | hostId)`.
pub fn qr_pair_key(secret: &[u8], client_id: &str, host_id: &str) -> [u8; 32] {
    hmac(secret, &[b"airbridge/v2/pair|", client_id.as_bytes(), b"|", host_id.as_bytes()])
}

/// Mode `confirm`: `K = HKDF(Z, salt = cNonce | hNonce, info = "airbridge/v2/pairkey|" | clientId | "|" | hostId)`.
pub fn confirm_pair_key(z: &[u8], c_nonce: &[u8], h_nonce: &[u8], client_id: &str, host_id: &str) -> [u8; 32] {
    let salt = [c_nonce, h_nonce].concat();
    hkdf(z, &salt, &[b"airbridge/v2/pairkey|", client_id.as_bytes(), b"|", host_id.as_bytes()])
}

/// The 6 digits both users compare: first 4 bytes of `HMAC(Z, "airbridge/v2/confirm|" | T)` mod 1 000 000.
pub fn confirm_digits(z: &[u8], t: &[u8]) -> String {
    let m = hmac(z, &[b"airbridge/v2/confirm|", t]);
    format!("{:06}", u32::from_be_bytes([m[0], m[1], m[2], m[3]]) % 1_000_000)
}

pub fn auth_mac(k: &[u8], t: &[u8]) -> [u8; 32] {
    hmac(k, &[b"auth|", t])
}
pub fn auth_ack_mac(k: &[u8], t: &[u8]) -> [u8; 32] {
    hmac(k, &[b"auth_ack|", t])
}
pub fn pair_proof(k: &[u8], t: &[u8]) -> [u8; 32] {
    hmac(k, &[b"pair|", t])
}
pub fn pair_ack_proof(k: &[u8], t: &[u8]) -> [u8; 32] {
    hmac(k, &[b"pair_ack|", t])
}

/// §3.6: `(k_c2h, k_h2c)` from `HKDF(Z, salt = cNonce | hNonce, info = "airbridge/v2/session|" | T, 64)`.
pub fn session_keys(z: &[u8], c_nonce: &[u8], h_nonce: &[u8], t: &[u8]) -> ([u8; 32], [u8; 32]) {
    let salt = [c_nonce, h_nonce].concat();
    let k: [u8; 64] = hkdf(z, &salt, &[b"airbridge/v2/session|", t]);
    (k[..32].try_into().unwrap(), k[32..].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_agree() {
        let a = Ephemeral::generate();
        let b = Ephemeral::generate();
        assert_eq!(a.shared_secret(&b.public_bytes()), b.shared_secret(&a.public_bytes()));
        assert_eq!(a.public_bytes()[0], 0x04);
    }

    #[test]
    fn rejects_bad_points() {
        let a = Ephemeral::generate();
        assert!(a.shared_secret(&[0x04; 65]).is_none(), "not on the curve");
        assert!(a.shared_secret(&a.public_bytes()[..64]).is_none(), "too short");
        let mut compressed = a.public_bytes();
        compressed[0] = 0x02;
        assert!(a.shared_secret(&compressed).is_none(), "only uncompressed keys");
    }

    #[test]
    fn digits_are_six() {
        let d = confirm_digits(&[1; 32], b"t");
        assert_eq!(d.len(), 6);
        assert!(d.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn mac_compare() {
        assert!(mac_equals(&[1, 2, 3], &[1, 2, 3]));
        assert!(!mac_equals(&[1, 2, 3], &[1, 2, 4]));
        assert!(!mac_equals(&[1, 2], &[1, 2, 3]));
    }
}
