//! §2.4: `airbridge://pair?v=2&id=…&name=…&plat=…&addr=…&port=…&k=…`

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairLink {
    pub id: String,
    pub name: String,
    pub plat: String,
    pub addr: Option<String>,
    pub port: Option<u16>,
    /// The 32-byte pairing secret.
    pub secret: [u8; 32],
}

impl PairLink {
    pub fn to_url(&self) -> String {
        let mut s = format!(
            "airbridge://pair?v=2&id={}&name={}&plat={}",
            enc(&self.id),
            enc(&self.name),
            enc(&self.plat)
        );
        if let Some(a) = &self.addr {
            s.push_str(&format!("&addr={}", enc(a)));
        }
        if let Some(p) = self.port {
            s.push_str(&format!("&port={p}"));
        }
        s.push_str(&format!("&k={}", URL_SAFE_NO_PAD.encode(self.secret)));
        s
    }

    /// `None` for anything that isn't a v2 pairing link with an id and a 32-byte secret.
    pub fn parse(text: &str) -> Option<PairLink> {
        let rest = text.trim().strip_prefix("airbridge://pair?")?;
        let get = |key: &str| -> Option<String> {
            rest.split('&').find_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                (k == key).then(|| dec(v))
            })
        };
        if get("v")? != "2" {
            return None;
        }
        let id = get("id").filter(|s| !s.is_empty())?;
        let secret: [u8; 32] = URL_SAFE_NO_PAD.decode(get("k")?.trim_end_matches('=')).ok()?.try_into().ok()?;
        Some(PairLink {
            id,
            name: get("name").unwrap_or_default(),
            plat: get("plat").unwrap_or_default(),
            addr: get("addr").filter(|s| !s.is_empty()),
            port: get("port").and_then(|p| p.parse().ok()),
            secret,
        })
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PairLink {
        PairLink {
            id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            name: "Shazan's Laptop & Co".into(),
            plat: "linux".into(),
            addr: Some("192.168.1.20".into()),
            port: Some(47633),
            secret: [7; 32],
        }
    }

    #[test]
    fn round_trip() {
        let l = sample();
        let url = l.to_url();
        assert!(url.contains("name=Shazan%27s%20Laptop%20%26%20Co"));
        assert_eq!(PairLink::parse(&url), Some(l));
    }

    #[test]
    fn rejects_bad_links() {
        assert_eq!(PairLink::parse("airbridge://pair?v=1&id=x&k=AAAA"), None, "old version");
        assert_eq!(PairLink::parse("https://example.com"), None);
        let short = sample().to_url().replace(&URL_SAFE_NO_PAD.encode([7u8; 32]), "AAAA");
        assert_eq!(PairLink::parse(&short), None, "secret must be 32 bytes");
    }

    #[test]
    fn tolerates_padding_and_plus() {
        let l = sample();
        let url = l.to_url().replace("%20", "+") + "=";
        assert_eq!(PairLink::parse(&url).map(|p| p.name), Some(l.name));
    }
}
