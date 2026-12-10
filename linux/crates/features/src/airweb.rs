//! AirWeb (docs/airweb.md): the pieces of the host that decide, with no sockets: reading a request head, the session
//! token, client ids and labels, the pool's signature, id lists, safe names, response heads, the QR code as SVG, the
//! short link with its lock-out, and the names inside a zip. The same rules as the phone's, the Mac's and the PC's host,
//! so a browser can't tell them apart.

use std::collections::{HashMap, HashSet};

/// One request head (no body bytes).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    pub method: String,
    /// Decoded path without the query.
    pub path: String,
    pub query: HashMap<String, String>,
    /// Lower-case names.
    pub headers: HashMap<String, String>,
}

impl Request {
    pub fn q(&self, k: &str) -> &str {
        self.query.get(k).map(String::as_str).unwrap_or("")
    }
    /// None when absent; Some(-1) when malformed.
    pub fn content_length(&self) -> Option<i64> {
        let v = self.headers.get("content-length")?;
        if v.is_empty() || v.len() > 18 || !v.bytes().all(|b| b.is_ascii_digit()) {
            return Some(-1);
        }
        v.parse().ok()
    }
}

pub const MAX_HEAD: usize = 16 * 1024;

/// The end of the head in `buf` (the index after the blank line), when it has arrived.
pub fn head_end(buf: &[u8]) -> Option<usize> {
    let mut i = 0;
    // A stray CRLF before the request line is tolerated.
    while buf.get(i..i + 2) == Some(b"\r\n") {
        i += 2;
    }
    buf[i..].windows(4).position(|w| w == b"\r\n\r\n").map(|p| i + p + 4).or_else(|| buf[i..].windows(2).position(|w| w == b"\n\n").map(|p| i + p + 2))
}

fn decode(s: &str, plus_is_space: bool) -> String {
    let s = if plus_is_space { s.replace('+', " ") } else { s.to_string() };
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or(s)
}

/// Request line and headers; None when malformed, too big or not HTTP/1.x.
pub fn parse_head(head: &[u8]) -> Option<Request> {
    if head.len() > MAX_HEAD {
        return None;
    }
    // ISO-8859-1 on the wire: one byte, one char.
    let text: String = head.iter().map(|&b| b as char).collect();
    let mut lines = text.split('\n').map(|l| l.trim_end_matches('\r')).skip_while(|l| l.is_empty()).take_while(|l| !l.is_empty());
    let first = lines.next()?;
    let parts: Vec<&str> = first.split(' ').collect();
    if parts.len() != 3 || !parts[2].starts_with("HTTP/1.") {
        return None;
    }
    let method = parts[0];
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) || !parts[1].starts_with('/') {
        return None;
    }
    let (raw_path, raw_query) = parts[1].split_once('?').unwrap_or((parts[1], ""));
    let mut req = Request { method: method.into(), path: decode(raw_path, false), ..Default::default() };
    for pair in raw_query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        req.query.entry(decode(k, true)).or_insert_with(|| decode(v, true)); // first wins
    }
    for (n, l) in lines.enumerate() {
        if n >= 100 {
            return None;
        }
        let (name, value) = l.split_once(':')?;
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim().to_string());
        if name.is_empty() {
            return None;
        }
        if name == "content-length" && req.headers.get(&name).is_some_and(|p| *p != value) {
            return None; // two different lengths: refuse (request smuggling)
        }
        req.headers.insert(name, value);
    }
    Some(req)
}

pub const PAGE_HEADERS: &str = "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; \
connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nX-Frame-Options: DENY\r\n";

pub fn head(code: u16, reason: &str, kind: &str, length: Option<u64>, extra: &str) -> String {
    let mut s = format!("HTTP/1.1 {code} {reason}\r\nContent-Type: {kind}\r\n");
    if let Some(l) = length {
        s.push_str(&format!("Content-Length: {l}\r\n"));
    }
    s.push_str("Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n");
    s.push_str(extra);
    s.push_str("Connection: close\r\n\r\n");
    s
}

/// Constant-time token check.
pub fn token_matches(given: &str, expected: &str) -> bool {
    if given.is_empty() || expected.is_empty() || given.len() != expected.len() {
        return false;
    }
    given.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// The page's random client id, when it's 8 to 40 of A-Za-z0-9_-.
pub fn clean_client_id(raw: &str) -> Option<String> {
    ((8..=40).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).then(|| raw.to_string())
}

/// A device label: no control characters, collapsed spaces, at most 40 characters, "Browser" when empty.
pub fn clean_label(raw: &str) -> String {
    let t: String = raw.chars().filter(|c| *c >= ' ' && *c != '\u{7f}' && *c != '\u{2028}' && *c != '\u{2029}').collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = t.chars().take(40).collect::<String>().trim_end().to_string();
    if t.is_empty() {
        "Browser".into()
    } else {
        t
    }
}

/// One file in the pool.
#[derive(Debug, Clone, PartialEq)]
pub struct WebFile {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub mime: Option<String>,
    pub added: u64,
    /// A browser's label (None = this computer).
    pub by: Option<String>,
    /// The uploading page's client id.
    pub owner: Option<String>,
}

/// A short fingerprint of the pool (FNV-1a): the page sends it back to skip an unchanged list.
pub fn signature(pool: &[WebFile]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |x: u64| h = (h ^ x).wrapping_mul(0x100000001b3);
    let mix_s = |s: Option<&str>, mix: &mut dyn FnMut(u64)| match s {
        None => mix(u64::MAX),
        Some(s) => {
            for c in s.encode_utf16() {
                mix(c as u64);
            }
            mix(0x1f);
        }
    };
    for f in pool {
        mix(f.id);
        mix_s(Some(&f.name), &mut mix);
        mix(f.size);
        mix(f.added);
        mix_s(f.by.as_deref(), &mut mix);
        mix_s(f.owner.as_deref(), &mut mix);
    }
    mix(pool.len() as u64);
    format!("{h:x}")
}

/// `1-40,1000001,1000003-1000010` → ids in that order (each once, at most `limit`); None when blank (everything).
pub fn parse_ids(raw: &str, limit: usize) -> Option<Vec<u64>> {
    if raw.trim().is_empty() {
        return None;
    }
    let (mut seen, mut order) = (HashSet::new(), Vec::new());
    for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.parse::<u64>(), b.parse::<u64>()),
            None => (part.parse::<u64>(), part.parse::<u64>()),
        };
        let (Ok(a), Ok(b)) = (a, b) else { continue };
        let mut id = a;
        while id <= b && order.len() < limit {
            if seen.insert(id) {
                order.push(id);
            }
            id += 1;
        }
    }
    Some(order)
}

pub fn base_name(raw: &str) -> String {
    raw.rsplit(['/', '\\']).next().unwrap_or("").trim().to_string()
}

pub fn content_disposition(name: &str) -> String {
    let clean: String = name.chars().filter(|c| *c >= ' ' && *c != '\u{7f}').collect();
    let clean = if clean.is_empty() { "file".to_string() } else { clean };
    let ascii: String = clean.chars().map(|c| if (' '..='~').contains(&c) && c != '"' && c != '\\' { c } else { '_' }).collect();
    let mut enc = String::new();
    for b in clean.bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{enc}")
}

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// A JSON string, with `<` and the line separators escaped (safe to put anywhere in a page).
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' || c == '\u{2028}' || c == '\u{2029}' || c == '<' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A QR matrix (true = dark, no quiet zone) as an SVG with the 4-module quiet zone, black on white.
pub fn qr_svg(m: &[Vec<bool>]) -> String {
    let (n, q) = (m.len(), 4);
    let mut s = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {0} {0}\" shape-rendering=\"crispEdges\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/><path fill=\"#000\" d=\"", n + 2 * q);
    for (y, row) in m.iter().enumerate() {
        let mut x = 0;
        while x < n {
            if !row[x] {
                x += 1;
                continue;
            }
            let mut e = x;
            while e < n && row[e] {
                e += 1;
            }
            s.push_str(&format!("M{} {}h{}v1h-{}z", x + q, y + q, e - x, e - x));
            x = e;
        }
    }
    s.push_str("\"/></svg>");
    s
}

pub fn notice_page(title: &str, detail: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>AirWeb</title>\
<style>body{{font-family:-apple-system,system-ui,\"Segoe UI\",Roboto,sans-serif;background:#f4f4f3;color:#1b1b1b;margin:0;padding:24px;line-height:1.5}}\
@media (prefers-color-scheme:dark){{body{{background:#161616;color:#ececec}}}}main{{max-width:32rem;margin:10vh auto}}</style></head>\
<body><main><h1 style=\"font-size:1.4rem\">{}</h1><p>{}</p></main></body></html>",
        escape_html(title),
        escape_html(detail)
    )
}

pub fn expired_page() -> String {
    notice_page("This link has stopped working", "Scan the code on the computer again to get a new link.")
}

/// What a typed short code gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Short {
    Match,
    Miss,
    Locked,
}

/// The short link (docs/airweb.md): made when a connected page asks, 10 minutes, six characters without look-alikes,
/// and 8 wrong guesses in a minute refuse every try until the minute is over. Times in ms on the caller's clock.
#[derive(Debug, Default)]
pub struct ShortLink {
    code: Option<String>,
    until: u64,
    window: Option<u64>,
    misses: u32,
}

impl ShortLink {
    pub const ALPHABET: &'static [u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
    pub const TTL_MS: u64 = 600_000;
    pub const WINDOW_MS: u64 = 60_000;
    pub const MAX_MISSES: u32 = 8;

    /// The live code (made from `random` if there is none or it ran out) and its seconds left.
    pub fn issue(&mut self, now: u64, random: impl FnOnce() -> [u8; 6]) -> (String, u64) {
        if self.code.is_none() || now >= self.until {
            let r = random();
            self.code = Some(r.iter().map(|b| Self::ALPHABET[*b as usize % Self::ALPHABET.len()] as char).collect());
            self.until = now + Self::TTL_MS;
        }
        (self.code.clone().unwrap_or_default(), (self.until - now).div_ceil(1000))
    }

    /// What someone typed after `/j/` (any case).
    pub fn check(&mut self, given: &str, now: u64) -> Short {
        if self.window.is_none_or(|w| now.saturating_sub(w) >= Self::WINDOW_MS) {
            self.window = Some(now);
            self.misses = 0;
        }
        if self.misses >= Self::MAX_MISSES {
            return Short::Locked;
        }
        let ok = self.code.as_deref().is_some_and(|c| now < self.until && token_matches(&given.to_ascii_uppercase(), c));
        if ok {
            return Short::Match;
        }
        self.misses += 1;
        Short::Miss
    }
}

/// Names made safe and unique inside a zip: no folders or control characters, `photo (2).jpg` for a repeat (any case).
pub fn unique_zip_name(used: &mut HashSet<String>, raw: &str) -> String {
    let name: String = raw.chars().map(|c| if c < ' ' || c == '/' || c == '\\' || c == ':' { '_' } else { c }).collect();
    let mut name = name.trim().to_string();
    if name.is_empty() || name == "." || name == ".." {
        name = "file".into();
    }
    if name.len() > 200 {
        name = name.chars().take(100).collect();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.clone(), String::new()),
    };
    let mut candidate = name.clone();
    let mut i = 2;
    while !used.insert(candidate.to_lowercase()) {
        candidate = format!("{stem} ({i}){ext}");
        i += 1;
    }
    candidate
}

/// "Chrome on Windows", "Chrome on Windows 2": the connected browsers, oldest first, with the same label numbered.
pub fn number_labels(labels: &[String]) -> Vec<String> {
    let mut total: HashMap<&str, usize> = HashMap::new();
    for l in labels {
        *total.entry(l).or_default() += 1;
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    labels
        .iter()
        .map(|l| {
            let k = seen.entry(l).or_default();
            *k += 1;
            if total[l.as_str()] > 1 {
                format!("{l} {k}")
            } else {
                l.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_parse_and_bad_ones_are_refused() {
        let raw = b"\r\nGET /d/12/My%20File.pdf?t=abc&c=client1234&w=Chrome+on+Mac HTTP/1.1\r\nHost: 10.0.0.5:47650\r\nContent-Length: 5\r\n\r\nhello";
        let end = head_end(raw).unwrap();
        assert_eq!(&raw[end..], b"hello");
        let r = parse_head(&raw[..end]).unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.q("t"), r.q("w")), ("GET", "/d/12/My File.pdf", "abc", "Chrome on Mac"));
        assert_eq!((r.headers["host"].as_str(), r.content_length()), ("10.0.0.5:47650", Some(5)));
        assert!(parse_head(b"get / HTTP/1.1\r\n\r\n").is_none());
        assert!(parse_head(b"GET x HTTP/1.1\r\n\r\n").is_none());
        assert!(parse_head(b"GET / HTTP/2\r\n\r\n").is_none());
        assert!(parse_head(b"POST /u HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n").is_none(), "smuggling");
        assert_eq!(parse_head(b"POST /u HTTP/1.1\r\nContent-Length: 1x\r\n\r\n").unwrap().content_length(), Some(-1));
    }

    #[test]
    fn tokens_ids_labels_and_names() {
        assert!(token_matches("abc", "abc") && !token_matches("abd", "abc") && !token_matches("", "abc"));
        assert_eq!(clean_client_id("abcd1234"), Some("abcd1234".into()));
        assert_eq!(clean_client_id("short"), None);
        assert_eq!(clean_client_id("bad id here!"), None);
        assert_eq!(clean_label("  Chrome   on Mac "), "Chrome on Mac");
        assert_eq!(clean_label("on\nMac"), "onMac", "control characters go, as on the other hosts");
        assert_eq!(clean_label("\u{1}"), "Browser");
        assert_eq!(parse_ids("1-3, 2, 1000001", 10), Some(vec![1, 2, 3, 1000001]));
        assert_eq!(parse_ids("5-1,x", 10), Some(vec![]));
        assert_eq!(parse_ids(" ", 10), None);
        assert_eq!(parse_ids("1-100", 4), Some(vec![1, 2, 3, 4]));
        assert_eq!(base_name("C:\\a\\b.txt"), "b.txt");
        assert_eq!(content_disposition("ré\"sumé.pdf"), "attachment; filename=\"r__sum_.pdf\"; filename*=UTF-8''r%C3%A9%22sum%C3%A9.pdf");
        assert_eq!(json_string("a\"<\n"), "\"a\\\"\\u003c\\n\"");
        assert_eq!(number_labels(&["A".into(), "B".into(), "A".into()]), vec!["A 1", "B", "A 2"]);
        let mut used = HashSet::new();
        assert_eq!(unique_zip_name(&mut used, "Photo.jpg"), "Photo.jpg");
        assert_eq!(unique_zip_name(&mut used, "photo.JPG"), "photo (2).JPG");
        assert_eq!(unique_zip_name(&mut used, "../x"), ".._x");
    }

    #[test]
    fn the_signature_follows_the_pool() {
        let f = |id, name: &str| WebFile { id, name: name.into(), size: 3, mime: None, added: 1, by: None, owner: None };
        let a = signature(&[f(1, "a")]);
        assert_eq!(a, signature(&[f(1, "a")]));
        assert_ne!(a, signature(&[f(1, "b")]));
        assert_ne!(a, signature(&[]));
    }

    #[test]
    fn the_short_link_expires_and_locks_out_guessing() {
        let mut s = ShortLink::default();
        let (code, ttl) = s.issue(0, || [0, 1, 2, 3, 4, 5]);
        assert_eq!((code.as_str(), ttl), ("234567", 600));
        assert_eq!(s.issue(1000, || [9; 6]).0, "234567", "the same code while it lasts");
        assert_eq!(s.check("234567", 2000), Short::Match);
        for _ in 0..8 {
            assert_eq!(s.check("XXXXXX", 3000), Short::Miss);
        }
        assert_eq!(s.check("234567", 3000), Short::Locked, "locked even for the right code");
        assert_eq!(s.check("234567", 63_001), Short::Match, "a new minute");
        assert_eq!(s.check("234567", 700_000), Short::Miss, "expired");
    }

    #[test]
    fn qr_svgs_draw_runs() {
        let svg = qr_svg(&[vec![true, true, false], vec![false, true, false], vec![false, false, false]]);
        assert!(svg.contains("viewBox=\"0 0 11 11\"") && svg.contains("M4 4h2v1h-2z") && svg.contains("M5 5h1v1h-1z"));
    }
}
