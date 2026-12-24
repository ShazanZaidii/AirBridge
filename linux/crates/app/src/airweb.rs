//! AirWeb on this computer (docs/airweb.md): a plain HTTP/1.1 server (one request per connection) that serves the shared
//! page and pool to browsers on the same network, with the same routes, limits and page as the phone, the Mac and the PC.
//! One session: it lives until it's stopped (or 2 hours with nobody and nothing moving), so sharing more files later
//! joins the same link and pool. Uploads are kept in Downloads › AirBridge Transfers. The rules are `features::airweb`.

use features::airweb::{self as aw, Request, Short, ShortLink, WebFile};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

const PORTS: std::ops::Range<u16> = 47650..47660;
const UPLOAD_ID_BASE: u64 = 1_000_000;
const BUF: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 128;
const PER_IP: usize = 24;
const MAX_TRANSFERS: usize = 6;
const MAX_WAITING: usize = 32;
const TRANSFER_WAIT: Duration = Duration::from_secs(120);
const HEAD_DEADLINE: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(30);
const PEER_TTL: Duration = Duration::from_secs(20);
const MAX_PEERS: usize = 256;
const MAX_POOL: usize = 1000;
const MAX_LOGS: usize = 512;
const MAX_PEERS_LISTED: usize = 24;
const MAX_RETIRED: usize = 8;
const IDLE_STOP: Duration = Duration::from_secs(2 * 3600);

/// The shared page, byte-identical in every app.
const PAGE: &str = include_str!("../assets/airweb.html");

/// The page for a link that opens nothing. It says why ("gone", "short", "wait") in the visitor's language, and not whose computer this is.
fn stop_page(why: &str) -> String {
    PAGE.replace("{{NAME}}", "AirWeb").replace("data-stop=\"\"", &format!("data-stop=\"{why}\""))
}

struct Peer {
    label: String,
    joined: Instant,
    last: Instant,
}

/// A file in the pool: this computer's (`by` None) or a browser's upload.
#[derive(Clone)]
struct Entry {
    file: WebFile,
    path: PathBuf,
}

struct Inner {
    name: String,
    port: u16,
    token: Mutex<String>,
    retired: Mutex<Vec<String>>,
    short: Mutex<ShortLink>,
    pool: Mutex<Vec<Entry>>,
    next_id: AtomicU64,
    next_upload: AtomicU64,
    peers: Mutex<HashMap<String, Peer>>,
    got: Mutex<HashMap<String, HashSet<u64>>>,
    active: Mutex<HashMap<String, HashMap<u64, u32>>>,
    conns: AtomicUsize,
    per_ip: Mutex<HashMap<IpAddr, usize>>,
    slots: Semaphore,
    waiting: AtomicUsize,
    reserved: Mutex<u64>,
    /// Uploads arriving now: name, done, total.
    incoming: Mutex<HashMap<u64, (String, u64, u64)>>,
    last_busy: Mutex<Instant>,
    stopped: tokio::sync::watch::Sender<bool>,
    changed: Box<dyn Fn() + Send + Sync>,
    clock: Instant,
}

/// What the panel shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub link: String,
    pub base: String,
    pub peers: Vec<String>,
    /// id, name, size, by (None = this computer)
    pub files: Vec<(u64, String, u64, Option<String>)>,
    /// name, done, total
    pub incoming: Vec<(String, u64, u64)>,
    pub short: Option<(String, u64)>,
}

#[derive(Clone)]
pub struct Session(Arc<Inner>);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn new_token() -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// This computer's addresses on the local network, the one other devices reach first (not a VPN's, #75).
pub fn addresses() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(ip) = net::iface::lan_ipv4() {
        out.push(ip.to_string());
    }
    // Other interfaces (a hotspot, Ethernet beside Wi-Fi), from the kernel's list.
    if let Ok(t) = std::fs::read_to_string("/proc/net/fib_trie") {
        let mut lines = t.lines().peekable();
        while let Some(l) = lines.next() {
            if let (Some(ip), Some(next)) = (l.trim().strip_prefix("|-- "), lines.peek()) {
                let tunnel = net::iface::ipv4_addrs().iter().any(|(n, a)| a.to_string() == ip && net::iface::is_virtual(n));
                if next.contains("/32 host LOCAL") && !ip.starts_with("127.") && !tunnel && !out.iter().any(|o| o == ip) {
                    out.push(ip.to_string());
                }
            }
        }
    }
    out
}

fn free_space(dir: &Path) -> i64 {
    let probe = if dir.exists() { dir.to_path_buf() } else { dir.parent().map(Path::to_path_buf).unwrap_or_else(|| "/".into()) };
    match rustix::fs::statvfs(&probe) {
        Ok(s) => (s.f_bavail * s.f_frsize) as i64,
        Err(_) => -1,
    }
}

impl Session {
    /// Starts the server; None when no port of 47650…47659 is free.
    pub async fn start(name: String, changed: impl Fn() + Send + Sync + 'static) -> Option<Session> {
        let mut listener = None;
        for p in PORTS {
            if let Ok(l) = TcpListener::bind(("0.0.0.0", p)).await {
                listener = Some(l);
                break;
            }
        }
        let listener = listener?;
        let port = listener.local_addr().ok()?.port();
        let (stopped, _) = tokio::sync::watch::channel(false);
        let s = Session(Arc::new(Inner {
            name,
            port,
            token: Mutex::new(new_token()),
            retired: Mutex::default(),
            short: Mutex::default(),
            pool: Mutex::default(),
            next_id: AtomicU64::new(1),
            next_upload: AtomicU64::new(UPLOAD_ID_BASE),
            peers: Mutex::default(),
            got: Mutex::default(),
            active: Mutex::default(),
            conns: AtomicUsize::new(0),
            per_ip: Mutex::default(),
            slots: Semaphore::new(MAX_TRANSFERS),
            waiting: AtomicUsize::new(0),
            reserved: Mutex::new(0),
            incoming: Mutex::default(),
            last_busy: Mutex::new(Instant::now()),
            stopped,
            changed: Box::new(changed),
            clock: Instant::now(),
        }));
        let me = s.clone();
        tokio::spawn(async move { me.accept(listener).await });
        let me = s.clone();
        tokio::spawn(async move { me.sweep().await });
        Some(s)
    }

    pub fn stop(&self) {
        let _ = self.0.stopped.send(true);
    }

    pub fn running(&self) -> bool {
        !*self.0.stopped.borrow()
    }

    pub fn link(&self) -> String {
        let a = addresses().into_iter().next().unwrap_or_else(|| "localhost".into());
        format!("http://{a}:{}/?t={}", self.0.port, self.0.token.lock().unwrap())
    }

    /// A new link on purpose: pages open on the old one are told where to go.
    pub fn new_link(&self) {
        let mut t = self.0.token.lock().unwrap();
        let mut r = self.0.retired.lock().unwrap();
        r.push(std::mem::replace(&mut *t, new_token()));
        while r.len() > MAX_RETIRED {
            r.remove(0);
        }
        drop((t, r));
        (self.0.changed)();
    }

    pub fn short(&self) -> (String, u64) {
        let now = self.0.clock.elapsed().as_millis() as u64;
        self.0.short.lock().unwrap().issue(now, || {
            use rand::RngCore;
            let mut b = [0u8; 6];
            rand::rngs::OsRng.fill_bytes(&mut b);
            b
        })
    }

    /// Shares these files from this computer.
    pub fn add(&self, paths: Vec<PathBuf>) {
        let mut pool = self.0.pool.lock().unwrap();
        for p in paths {
            let Ok(meta) = std::fs::metadata(&p) else { continue };
            if !meta.is_file() || pool.len() >= MAX_POOL || pool.iter().any(|e| e.path == p) {
                continue;
            }
            let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
            pool.push(Entry { file: WebFile { id, name, size: meta.len(), mime: None, added: now_ms(), by: None, owner: None }, path: p });
        }
        drop(pool);
        (self.0.changed)();
    }

    /// Stops sharing a file (an upload stays in the save folder).
    pub fn remove(&self, id: u64) {
        self.0.pool.lock().unwrap().retain(|e| e.file.id != id);
        (self.0.changed)();
    }

    pub fn view(&self) -> View {
        let link = self.link();
        let base = link.split("/?").next().unwrap_or("").to_string();
        let files = self.0.pool.lock().unwrap().iter().map(|e| (e.file.id, e.file.name.clone(), e.file.size, e.file.by.clone())).collect();
        let incoming = self.0.incoming.lock().unwrap().values().cloned().collect();
        View { link, base, peers: self.peers().into_iter().map(|(_, l)| l).collect(), files, incoming, short: None }
    }

    // ------------------------------------------------------------------------------------------- who is connected

    fn peers(&self) -> Vec<(String, String)> {
        let p = self.0.peers.lock().unwrap();
        let mut list: Vec<(&String, &Peer)> = p.iter().collect();
        list.sort_by_key(|(_, x)| x.joined);
        let labels = aw::number_labels(&list.iter().map(|(_, x)| x.label.clone()).collect::<Vec<_>>());
        list.into_iter().zip(labels).map(|((id, _), l)| (id.clone(), l)).collect()
    }

    fn touch(&self, id: Option<&str>, label: &str) -> Option<String> {
        let id = id?;
        let label = aw::clean_label(label);
        let changed;
        {
            let mut p = self.0.peers.lock().unwrap();
            let now = Instant::now();
            match p.get_mut(id) {
                Some(x) => {
                    x.last = now;
                    changed = x.label != label;
                    x.label = label.clone();
                }
                None => {
                    if p.len() >= MAX_PEERS {
                        if let Some(old) = p.iter().min_by_key(|(_, x)| x.last).map(|(k, _)| k.clone()) {
                            p.remove(&old);
                        }
                    }
                    p.insert(id.into(), Peer { label: label.clone(), joined: now, last: now });
                    changed = true;
                }
            }
        }
        if changed {
            (self.0.changed)();
        }
        self.peers().into_iter().find(|(i, _)| i == id).map(|(_, l)| l)
    }

    fn busy(&self) {
        *self.0.last_busy.lock().unwrap() = Instant::now();
    }

    /// Every couple of seconds: quiet browsers leave; a session nobody uses for 2 hours ends.
    async fn sweep(&self) {
        let mut stop = self.0.stopped.subscribe();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                _ = stop.changed() => return,
            }
            let gone = {
                let mut p = self.0.peers.lock().unwrap();
                let before = p.len();
                p.retain(|_, x| x.last.elapsed() < PEER_TTL);
                before != p.len()
            };
            if gone {
                (self.0.changed)();
            }
            let moving = MAX_TRANSFERS - self.0.slots.available_permits();
            if !self.0.peers.lock().unwrap().is_empty() || moving > 0 {
                self.busy();
            } else if self.0.last_busy.lock().unwrap().elapsed() > IDLE_STOP {
                self.stop();
                (self.0.changed)();
                return;
            }
        }
    }

    fn mark_got(&self, c: Option<&str>, id: u64) {
        let Some(c) = c else { return };
        let mut g = self.0.got.lock().unwrap();
        if !g.contains_key(c) && g.len() >= MAX_LOGS {
            if let Some(k) = g.keys().next().cloned() {
                g.remove(&k);
            }
        }
        g.entry(c.into()).or_default().insert(id);
    }

    fn mark_active(&self, c: Option<&str>, id: u64, up: bool) {
        let Some(c) = c else { return };
        let mut a = self.0.active.lock().unwrap();
        let m = a.entry(c.into()).or_default();
        let n = m.entry(id).or_default();
        if up {
            *n += 1;
        } else {
            *n = n.saturating_sub(1);
            if *n == 0 {
                m.remove(&id);
            }
        }
    }

    async fn slot(&self) -> Option<tokio::sync::SemaphorePermit<'_>> {
        if let Ok(p) = self.0.slots.try_acquire() {
            return Some(p);
        }
        if self.0.waiting.fetch_add(1, Ordering::Relaxed) >= MAX_WAITING {
            self.0.waiting.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        let r = timeout(TRANSFER_WAIT, self.0.slots.acquire()).await.ok().and_then(|p| p.ok());
        self.0.waiting.fetch_sub(1, Ordering::Relaxed);
        r
    }

    // ------------------------------------------------------------------------------------------- connections

    async fn accept(&self, listener: TcpListener) {
        let mut stop = self.0.stopped.subscribe();
        loop {
            let (tcp, addr) = tokio::select! {
                r = listener.accept() => match r { Ok(x) => x, Err(_) => continue },
                _ = stop.changed() => return,
            };
            let ip = addr.ip();
            let admitted = {
                let mut per = self.0.per_ip.lock().unwrap();
                let n = per.entry(ip).or_default();
                if self.0.conns.load(Ordering::Relaxed) >= MAX_CONNECTIONS || *n >= PER_IP {
                    false
                } else {
                    *n += 1;
                    self.0.conns.fetch_add(1, Ordering::Relaxed);
                    true
                }
            };
            if !admitted {
                tokio::spawn(async move {
                    let mut tcp = tcp;
                    let body = "503 Service Unavailable\n";
                    let _ = timeout(Duration::from_millis(1500), async {
                        let _ = tcp.write_all(aw::head(503, "Service Unavailable", "text/plain; charset=utf-8", Some(body.len() as u64), "Retry-After: 3\r\n").as_bytes()).await;
                        let _ = tcp.write_all(body.as_bytes()).await;
                    })
                    .await;
                });
                continue;
            }
            let me = self.clone();
            tokio::spawn(async move {
                let _ = me.serve(tcp).await;
                me.0.conns.fetch_sub(1, Ordering::Relaxed);
                let mut per = me.0.per_ip.lock().unwrap();
                if let Some(n) = per.get_mut(&ip) {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        per.remove(&ip);
                    }
                }
            });
        }
    }

    async fn serve(&self, mut s: TcpStream) -> std::io::Result<()> {
        let _ = s.set_nodelay(true);
        let mut buf = Vec::with_capacity(4096);
        let head = timeout(HEAD_DEADLINE, async {
            let mut tmp = [0u8; 4096];
            loop {
                if let Some(end) = aw::head_end(&buf) {
                    return Some(end);
                }
                if buf.len() > aw::MAX_HEAD {
                    return None;
                }
                let n = s.read(&mut tmp).await.ok()?;
                if n == 0 {
                    return None;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
        })
        .await
        .ok()
        .flatten();
        let Some(end) = head else { return simple(&mut s, 400, "Bad Request", "").await };
        let Some(req) = aw::parse_head(&buf[..end]) else { return simple(&mut s, 400, "Bad Request", "").await };
        let rest = buf[end..].to_vec();
        let get = req.method == "GET" || req.method == "HEAD";
        // The one way in without the token: a short code a connected page asked for.
        if req.path.starts_with("/j/") && get {
            return self.short_jump(&mut s, &req).await;
        }
        let token = self.0.token.lock().unwrap().clone();
        if !aw::token_matches(req.q("t"), &token) {
            let retired = self.0.retired.lock().unwrap().iter().any(|r| aw::token_matches(req.q("t"), r));
            if retired {
                let to = format!("/?t={token}");
                if req.path == "/api/state" && req.method == "GET" {
                    return json(&mut s, 200, "OK", &format!("{{\"moved\":{}}}", aw::json_string(&to))).await;
                }
                if req.path == "/" && get {
                    let body = "This link was replaced. Opening the new one…\n";
                    s.write_all(aw::head(302, "Found", "text/plain; charset=utf-8", Some(body.len() as u64), &format!("Location: {to}\r\n")).as_bytes()).await?;
                    if req.method != "HEAD" {
                        s.write_all(body.as_bytes()).await?;
                    }
                    return Ok(());
                }
            }
            if req.path == "/" && req.method == "GET" {
                return html(&mut s, 403, "Forbidden", &stop_page("gone"), false).await;
            }
            return simple(&mut s, 403, "Forbidden", "").await;
        }
        match req.path.as_str() {
            "/" if get => html(&mut s, 200, "OK", &PAGE.replace("{{NAME}}", &aw::escape_html(&self.0.name)), req.method == "HEAD").await,
            "/api/state" if req.method == "GET" => self.state(&mut s, &req).await,
            "/qr.svg" if req.method == "GET" => self.qr(&mut s, &req).await,
            "/api/short" if req.method == "POST" => {
                let (code, ttl) = self.short();
                json(&mut s, 200, "OK", &format!("{{\"code\":\"{code}\",\"ttl\":{ttl}}}")).await
            }
            "/z" if get => self.zip(&mut s, &req).await,
            "/u" if req.method == "POST" => self.upload(&mut s, &req, rest).await,
            p if p.starts_with("/d/") && get => self.download(&mut s, &req).await,
            "/" | "/api/state" | "/qr.svg" | "/api/short" | "/z" | "/u" => simple(&mut s, 405, "Method Not Allowed", "").await,
            p if p.starts_with("/d/") => simple(&mut s, 405, "Method Not Allowed", "").await,
            _ => simple(&mut s, 404, "Not Found", "").await,
        }
    }

    async fn short_jump(&self, s: &mut TcpStream, req: &Request) -> std::io::Result<()> {
        let given = req.path["/j/".len()..].trim_end_matches('/').to_string();
        let now = self.0.clock.elapsed().as_millis() as u64;
        let outcome = self.0.short.lock().unwrap().check(&given, now);
        match outcome {
            Short::Match => {
                let body = "Opening AirWeb…\n";
                let token = self.0.token.lock().unwrap().clone();
                s.write_all(aw::head(302, "Found", "text/plain; charset=utf-8", Some(body.len() as u64), &format!("Location: /?t={token}\r\n")).as_bytes()).await?;
                if req.method != "HEAD" {
                    s.write_all(body.as_bytes()).await?;
                }
                Ok(())
            }
            Short::Miss => html(s, 404, "Not Found", &stop_page("short"), false).await,
            Short::Locked => html(s, 429, "Too Many Requests", &stop_page("wait"), false).await,
        }
    }

    fn pool(&self) -> Vec<WebFile> {
        self.0.pool.lock().unwrap().iter().map(|e| e.file.clone()).collect()
    }

    async fn state(&self, s: &mut TcpStream, req: &Request) -> std::io::Result<()> {
        let c = aw::clean_client_id(req.q("c"));
        self.touch(c.as_deref(), req.q("w"));
        let peers = self.peers();
        let pool = self.pool();
        let sig = aw::signature(&pool);
        let same = req.q("v") == sig;
        let ids: HashSet<u64> = pool.iter().map(|f| f.id).collect();
        let (got, act) = match c.as_deref() {
            None => (vec![], vec![]),
            Some(c) => {
                let mut got: Vec<u64> = self.0.got.lock().unwrap().get_mut(c).map(|g| {
                    g.retain(|x| ids.contains(x));
                    g.iter().copied().collect()
                }).unwrap_or_default();
                got.sort();
                let mut act: Vec<u64> = self.0.active.lock().unwrap().get(c).map(|a| a.keys().copied().filter(|x| ids.contains(x)).collect()).unwrap_or_default();
                act.sort();
                (got, act)
            }
        };
        let list = |v: &[u64]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
        let mut j = format!(
            "{{\"name\":{},\"free\":{},\"now\":{},\"poll\":{},\"v\":\"{sig}\",\"gn\":{},\"act\":[{}],\"dl\":{{}},\"count\":{},\"peers\":[",
            aw::json_string(&self.0.name),
            free_space(&crate::xfer::save_dir()),
            now_ms(),
            (2000 + 100 * peers.len()).clamp(2000, 8000),
            got.len(),
            list(&act),
            peers.len()
        );
        let mut shown: Vec<&(String, String)> = peers.iter().take(MAX_PEERS_LISTED).collect();
        if let Some(mine) = peers.iter().find(|(id, _)| Some(id) == c.as_ref()) {
            if !shown.iter().any(|(id, _)| Some(id) == c.as_ref()) {
                shown.pop();
                shown.push(mine);
            }
        }
        j.push_str(&shown.iter().map(|(id, l)| format!("{{\"id\":{},\"name\":{}}}", aw::json_string(id), aw::json_string(l))).collect::<Vec<_>>().join(","));
        j.push(']');
        let alts: Vec<String> = addresses().into_iter().take(4).map(|a| aw::json_string(&format!("http://{a}:{}/?t={}", self.0.port, self.0.token.lock().unwrap()))).collect();
        if alts.len() > 1 {
            j.push_str(&format!(",\"alts\":[{}]", alts.join(",")));
        }
        if c.is_some() && req.q("g") != got.len().to_string() {
            j.push_str(&format!(",\"got\":[{}]", list(&got)));
        }
        if same {
            j.push_str(",\"same\":true");
        } else {
            j.push_str(",\"files\":[");
            j.push_str(
                &pool
                    .iter()
                    .map(|f| {
                        let mut o = format!("{{\"id\":{},\"name\":{},\"size\":{},\"added\":{}", f.id, aw::json_string(&f.name), f.size, f.added);
                        if let Some(b) = &f.by {
                            o.push_str(&format!(",\"by\":{}", aw::json_string(b)));
                        }
                        if f.owner.is_some() && f.owner == c {
                            o.push_str(",\"own\":true");
                        }
                        o.push('}');
                        o
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            );
            j.push(']');
        }
        j.push('}');
        json(s, 200, "OK", &j).await
    }

    async fn qr(&self, s: &mut TcpStream, req: &Request) -> std::io::Result<()> {
        // The link the browser itself used (hotspot and Wi-Fi addresses differ), so whoever scans it can reach us.
        let host = req.headers.get("host").filter(|h| (3..=80).contains(&h.len()) && h.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)));
        let token = self.0.token.lock().unwrap().clone();
        let matrix = host.and_then(|h| qrcode::QrCode::new(format!("http://{h}/?t={token}")).ok()).map(|q| {
            let w = q.width();
            let colors = q.to_colors();
            (0..w).map(|y| (0..w).map(|x| colors[y * w + x] == qrcode::Color::Dark).collect()).collect::<Vec<Vec<bool>>>()
        });
        let Some(m) = matrix else { return simple(s, 404, "Not Found", "").await };
        let body = aw::qr_svg(&m);
        s.write_all(aw::head(200, "OK", "image/svg+xml; charset=utf-8", Some(body.len() as u64), "").as_bytes()).await?;
        s.write_all(body.as_bytes()).await
    }

    async fn download(&self, s: &mut TcpStream, req: &Request) -> std::io::Result<()> {
        let tail = &req.path["/d/".len()..];
        let id: Option<u64> = tail.split('/').next().and_then(|t| t.parse().ok());
        let entry = id.and_then(|id| self.0.pool.lock().unwrap().iter().find(|e| e.file.id == id).cloned());
        let Some(e) = entry else { return simple(s, 404, "Not Found", "").await };
        let kind = e.file.mime.clone().filter(|m| m.contains('/')).unwrap_or_else(|| "application/octet-stream".into());
        let extra = format!("Content-Disposition: {}\r\n", aw::content_disposition(&e.file.name));
        if req.method == "HEAD" {
            return s.write_all(aw::head(200, "OK", &kind, Some(e.file.size), &extra).as_bytes()).await;
        }
        let Some(_permit) = self.slot().await else { return simple(s, 503, "Service Unavailable", "Retry-After: 5\r\n").await };
        let c = aw::clean_client_id(req.q("c"));
        self.mark_active(c.as_deref(), e.file.id, true);
        let r = async {
            let Ok(mut f) = tokio::fs::File::open(&e.path).await else { return simple(s, 410, "Gone", "").await };
            s.write_all(aw::head(200, "OK", &kind, Some(e.file.size), &extra).as_bytes()).await?;
            let mut buf = vec![0u8; BUF];
            let mut sent = 0u64;
            while sent < e.file.size {
                let n = f.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                let k = (n as u64).min(e.file.size - sent) as usize; // never more than announced
                timeout(IDLE, s.write_all(&buf[..k])).await.map_err(|_| std::io::Error::other("stalled"))??;
                sent += k as u64;
                self.busy();
            }
            s.flush().await?;
            if sent == e.file.size {
                self.mark_got(c.as_deref(), e.file.id);
            }
            Ok(())
        }
        .await;
        self.mark_active(c.as_deref(), e.file.id, false);
        r
    }

    /// Several pool files as one zip, streamed: each file goes in as stored deflate blocks (no compression, any unzip
    /// reads it, streaming readers too), read once in 64 KB pieces; each counts as downloaded once it's through.
    async fn zip(&self, s: &mut TcpStream, req: &Request) -> std::io::Result<()> {
        let c = aw::clean_client_id(req.q("c"));
        let pool: Vec<Entry> = self.0.pool.lock().unwrap().clone();
        let chosen: Vec<Entry> = match aw::parse_ids(req.q("ids"), MAX_POOL * 4) {
            None => pool,
            Some(ids) => ids.iter().filter_map(|id| pool.iter().find(|e| e.file.id == *id).cloned()).collect(),
        };
        if chosen.is_empty() {
            return simple(s, 404, "Not Found", "").await;
        }
        let files: Vec<Entry> = chosen.into_iter().filter(|e| std::fs::File::open(&e.path).is_ok()).collect();
        if files.is_empty() {
            return simple(s, 410, "Gone", "").await;
        }
        let extra = format!("Content-Disposition: {}\r\n", aw::content_disposition(&format!("AirWeb-{}-files.zip", files.len())));
        if req.method == "HEAD" {
            return s.write_all(aw::head(200, "OK", "application/zip", None, &extra).as_bytes()).await;
        }
        let Some(_permit) = self.slot().await else { return simple(s, 503, "Service Unavailable", "Retry-After: 5\r\n").await };
        s.write_all(aw::head(200, "OK", "application/zip", None, &extra).as_bytes()).await?;
        let mut z = ZipOut::default();
        let mut used = HashSet::new();
        let mut buf = vec![0u8; 65_535];
        for e in &files {
            let Ok(mut f) = tokio::fs::File::open(&e.path).await else { continue };
            let name = aw::unique_zip_name(&mut used, &e.file.name);
            let (dt, tm) = dos_time(e.file.added);
            let start = z.start(&name, dt, tm);
            timeout(IDLE, s.write_all(&start)).await.map_err(|_| std::io::Error::other("stalled"))??;
            let mut crc = crc32fast::Hasher::new();
            let mut total = 0u64;
            loop {
                let n = f.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                crc.update(&buf[..n]);
                total += n as u64;
                let mut block = Vec::with_capacity(n + 5);
                block.push(0); // not final, stored
                block.extend_from_slice(&(n as u16).to_le_bytes());
                block.extend_from_slice(&(!(n as u16)).to_le_bytes());
                block.extend_from_slice(&buf[..n]);
                timeout(IDLE, s.write_all(&block)).await.map_err(|_| std::io::Error::other("stalled"))??;
                z.written += block.len() as u64;
                self.busy();
            }
            if total < e.file.size {
                // Shrank part-way: stop rather than send a broken zip.
                return Err(std::io::Error::other("a file changed while zipping"));
            }
            let end = z.finish(crc.finalize(), total);
            timeout(IDLE, s.write_all(&end)).await.map_err(|_| std::io::Error::other("stalled"))??;
            self.mark_got(c.as_deref(), e.file.id);
            if z.written > u32::MAX as u64 || z.entries.len() >= 65_535 {
                break; // past what a plain zip holds: the rest is left out
            }
        }
        let dir = z.central();
        s.write_all(&dir).await?;
        s.flush().await
    }

    async fn upload(&self, s: &mut TcpStream, req: &Request, mut rest: Vec<u8>) -> std::io::Result<()> {
        if req.headers.contains_key("transfer-encoding") {
            return simple(s, 411, "Length Required", "").await;
        }
        let len = match req.content_length() {
            None => return simple(s, 411, "Length Required", "").await,
            Some(l) if l < 0 => return simple(s, 400, "Bad Request", "").await,
            Some(l) => l as u64,
        };
        let raw = aw::base_name(req.q("n"));
        let mime = req.headers.get("content-type").map(|m| m.split(';').next().unwrap_or("").trim().to_string()).filter(|m| m.contains('/') && m != "application/octet-stream");
        let c = aw::clean_client_id(req.q("c"));
        let who = self.touch(c.as_deref(), req.q("w"));
        if self.0.pool.lock().unwrap().len() >= MAX_POOL {
            return json(s, 507, "Insufficient Storage", "{\"ok\":false,\"error\":\"full\"}").await;
        }
        let Some(_permit) = self.slot().await else { return simple(s, 503, "Service Unavailable", "Retry-After: 5\r\n").await };
        let dir = crate::xfer::save_dir();
        let room = {
            let free = free_space(&dir);
            let mut r = self.0.reserved.lock().unwrap();
            let ok = free < 0 || *r + len <= free as u64;
            if ok {
                *r += len;
            }
            ok
        };
        if !room {
            return json(s, 507, "Insufficient Storage", "{\"ok\":false,\"error\":\"space\"}").await;
        }
        let unreserve = || {
            let mut r = self.0.reserved.lock().unwrap();
            *r = r.saturating_sub(len);
        };
        let _ = std::fs::create_dir_all(&dir);
        let safe = features::xfer::safe_name(if raw.is_empty() { "file" } else { &raw });
        let final_name = features::xfer::unique_name(&safe, |n| dir.join(n).exists() || dir.join(format!("{n}.airweb-part")).exists());
        let part = dir.join(format!("{final_name}.airweb-part"));
        let Ok(mut out) = tokio::fs::File::create(&part).await else {
            unreserve();
            return json(s, 507, "Insufficient Storage", "{\"ok\":false,\"error\":\"save\"}").await;
        };
        if req.headers.get("expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue")) {
            s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        }
        let uid = self.0.next_upload.fetch_add(1, Ordering::Relaxed);
        self.0.incoming.lock().unwrap().insert(uid, (final_name.clone(), 0, len));
        (self.0.changed)();
        let r: std::io::Result<()> = async {
            rest.truncate(len as usize);
            out.write_all(&rest).await?;
            let mut got = rest.len() as u64;
            let mut buf = vec![0u8; BUF];
            let mut reported = 0u64;
            while got < len {
                let want = (len - got).min(BUF as u64) as usize;
                let n = timeout(IDLE, s.read(&mut buf[..want])).await.map_err(|_| std::io::Error::other("stalled"))??;
                if n == 0 {
                    return Err(std::io::Error::other("upload ended early"));
                }
                out.write_all(&buf[..n]).await?;
                got += n as u64;
                self.busy();
                if got - reported >= 1 << 20 {
                    reported = got;
                    if let Some(x) = self.0.incoming.lock().unwrap().get_mut(&uid) {
                        x.1 = got;
                    }
                    (self.0.changed)();
                }
            }
            out.flush().await?;
            Ok(())
        }
        .await;
        self.0.incoming.lock().unwrap().remove(&uid);
        unreserve();
        match r {
            Ok(()) => {
                let path = dir.join(&final_name);
                std::fs::rename(&part, &path)?;
                self.0.pool.lock().unwrap().push(Entry {
                    file: WebFile { id: uid, name: final_name.clone(), size: len, mime, added: now_ms(), by: Some(who.unwrap_or_else(|| "Browser".into())), owner: c },
                    path,
                });
                (self.0.changed)();
                json(s, 200, "OK", &format!("{{\"ok\":true,\"name\":{}}}", aw::json_string(&final_name))).await
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                (self.0.changed)();
                Err(e)
            }
        }
    }
}

async fn simple(s: &mut TcpStream, code: u16, reason: &str, extra: &str) -> std::io::Result<()> {
    let body = format!("{code} {reason}\n");
    s.write_all(aw::head(code, reason, "text/plain; charset=utf-8", Some(body.len() as u64), extra).as_bytes()).await?;
    s.write_all(body.as_bytes()).await
}

async fn html(s: &mut TcpStream, code: u16, reason: &str, page: &str, head_only: bool) -> std::io::Result<()> {
    s.write_all(aw::head(code, reason, "text/html; charset=utf-8", Some(page.len() as u64), aw::PAGE_HEADERS).as_bytes()).await?;
    if !head_only {
        s.write_all(page.as_bytes()).await?;
    }
    Ok(())
}

async fn json(s: &mut TcpStream, code: u16, reason: &str, body: &str) -> std::io::Result<()> {
    s.write_all(aw::head(code, reason, "application/json; charset=utf-8", Some(body.len() as u64), "").as_bytes()).await?;
    s.write_all(body.as_bytes()).await
}

/// The DOS date and time of `ms` (local), for zip entries.
fn dos_time(ms: u64) -> (u16, u16) {
    use chrono::{Datelike, TimeZone, Timelike};
    let t = chrono::Local.timestamp_millis_opt(ms as i64).single().unwrap_or_else(chrono::Local::now);
    let date = (((t.year() - 1980).clamp(0, 127) as u16) << 9) | ((t.month() as u16) << 5) | t.day() as u16;
    let time = ((t.hour() as u16) << 11) | ((t.minute() as u16) << 5) | (t.second() as u16 / 2);
    (date, time)
}

/// A zip written front to back: local headers with a data descriptor (sizes follow the data), then the directory.
#[derive(Default)]
struct ZipOut {
    written: u64,
    entries: Vec<(String, u16, u16, u32, u64, u64, u64)>, // name, date, time, crc, compressed, size, offset
    current: Option<(String, u16, u16, u64, u64)>,        // name, date, time, offset, data start
}

impl ZipOut {
    fn start(&mut self, name: &str, date: u16, time: u16) -> Vec<u8> {
        let mut h = Vec::with_capacity(30 + name.len());
        h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        h.extend_from_slice(&20u16.to_le_bytes());
        h.extend_from_slice(&0x0808u16.to_le_bytes()); // sizes in a data descriptor, UTF-8 names
        h.extend_from_slice(&8u16.to_le_bytes()); // deflate (stored blocks)
        h.extend_from_slice(&time.to_le_bytes());
        h.extend_from_slice(&date.to_le_bytes());
        h.extend_from_slice(&[0u8; 12]);
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(name.as_bytes());
        let offset = self.written;
        self.written += h.len() as u64;
        self.current = Some((name.into(), date, time, offset, self.written));
        h
    }

    /// The final (empty) block and the data descriptor.
    fn finish(&mut self, crc: u32, size: u64) -> Vec<u8> {
        let (name, date, time, offset, data) = self.current.take().unwrap_or_default();
        let mut t = vec![1u8, 0, 0, 0xff, 0xff];
        self.written += 5;
        let compressed = self.written - data;
        t.extend_from_slice(&0x0807_4b50u32.to_le_bytes());
        t.extend_from_slice(&crc.to_le_bytes());
        t.extend_from_slice(&(compressed as u32).to_le_bytes());
        t.extend_from_slice(&(size as u32).to_le_bytes());
        self.written += 16;
        self.entries.push((name, date, time, crc, compressed, size, offset));
        t
    }

    fn central(&mut self) -> Vec<u8> {
        let start = self.written;
        let mut d = Vec::new();
        for (name, date, time, crc, comp, size, off) in &self.entries {
            d.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            d.extend_from_slice(&20u16.to_le_bytes());
            d.extend_from_slice(&20u16.to_le_bytes());
            d.extend_from_slice(&0x0808u16.to_le_bytes());
            d.extend_from_slice(&8u16.to_le_bytes());
            d.extend_from_slice(&time.to_le_bytes());
            d.extend_from_slice(&date.to_le_bytes());
            d.extend_from_slice(&crc.to_le_bytes());
            d.extend_from_slice(&(*comp as u32).to_le_bytes());
            d.extend_from_slice(&(*size as u32).to_le_bytes());
            d.extend_from_slice(&(name.len() as u16).to_le_bytes());
            d.extend_from_slice(&[0u8; 8]); // extra, comment, disk, internal attributes
            d.extend_from_slice(&0u32.to_le_bytes()); // external attributes
            d.extend_from_slice(&(*off as u32).to_le_bytes());
            d.extend_from_slice(name.as_bytes());
        }
        let n = self.entries.len() as u16;
        d.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        d.extend_from_slice(&[0u8; 4]);
        d.extend_from_slice(&n.to_le_bytes());
        d.extend_from_slice(&n.to_le_bytes());
        d.extend_from_slice(&((d.len() - 4 - 4 - 4) as u32).to_le_bytes());
        d.extend_from_slice(&(start as u32).to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streamed_zip_is_a_real_zip() {
        let mut z = ZipOut::default();
        let mut bytes = z.start("a.txt", 0x5a21, 0);
        let data = b"hello zip";
        let mut crc = crc32fast::Hasher::new();
        crc.update(data);
        bytes.push(0);
        bytes.extend_from_slice(&(data.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&(!(data.len() as u16)).to_le_bytes());
        bytes.extend_from_slice(data);
        z.written += 5 + data.len() as u64;
        bytes.extend(z.finish(crc.finalize(), data.len() as u64));
        bytes.extend(z.central());
        assert_eq!(z.written as usize + bytes.len() - z.written as usize, bytes.len());
        // The end record points at the directory, which points back at the entry.
        let eocd = bytes.len() - 22;
        assert_eq!(&bytes[eocd..eocd + 4], &0x0605_4b50u32.to_le_bytes());
        let cd_off = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
        assert_eq!(&bytes[cd_off..cd_off + 4], &0x0201_4b50u32.to_le_bytes());
        let size = u32::from_le_bytes(bytes[cd_off + 24..cd_off + 28].try_into().unwrap());
        assert_eq!(size, 9);
    }
}
