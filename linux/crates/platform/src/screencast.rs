//! Wayland screen capture: the ScreenCast portal (xdg-desktop-portal) picks the monitor and opens a PipeWire remote;
//! a PipeWire stream on its own thread drains stale buffers, copies into a recycled buffer outside the mutex, and
//! publishes the newest [`FrameBuf`] via `Arc` + `Condvar` for zero-copy handoff. Dropping the capture ends the stream
//! and closes the portal session, so the desktop stops sharing the screen as soon as nobody mirrors this computer (#37).

use crate::capture::FrameBuf;
use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
use ashpd::desktop::PersistMode;
use pipewire as pw;
use pw::spa;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

fn token_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("airbridge/screencast.token")
}

#[derive(Default)]
struct SharedState {
    /// Newest frame handed off zero-copy via Arc.
    frame: Option<Arc<FrameBuf>>,
    /// Counts the frames the desktop delivered, so a grab can tell a new one from the one before.
    seq: u64,
    size: (usize, usize),
    /// The stream delivers R and B swapped (RGBx / RGBA); handled directly during I420 conversion.
    rgbx: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<SharedState>,
    ready: Condvar,
}

pub struct PortalCapture {
    shared: Arc<Shared>,
    /// Ends the stream; the thread then closes the portal session.
    stop: pw::channel::Sender<()>,
}

impl Drop for PortalCapture {
    fn drop(&mut self) {
        {
            let mut g = self.shared.state.lock().unwrap();
            g.closed = true;
            g.frame = None;
        }
        self.shared.ready.notify_all();
        let _ = self.stop.send(());
    }
}

impl PortalCapture {
    pub fn open(fps: u32) -> Result<PortalCapture, String> {
        let max_fps = fps.clamp(1, 60);
        let shared = Arc::new(Shared::default());
        let (stop, stopped) = pw::channel::channel::<()>();
        let (ready, started) = std::sync::mpsc::channel::<Result<(), String>>();
        let s = shared.clone();
        std::thread::Builder::new()
            .name("pipewire".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt,
                    Err(e) => return drop(ready.send(Err(e.to_string()))),
                };
                rt.block_on(async move {
                    let proxy = match Screencast::new().await {
                        Ok(p) => p,
                        Err(e) => return drop(ready.send(Err(format!("no ScreenCast portal: {e}")))),
                    };
                    let session = match proxy.create_session().await {
                        Ok(x) => x,
                        Err(e) => return drop(ready.send(Err(e.to_string()))),
                    };
                    match start_portal(&proxy, &session).await {
                        Ok((fd, node, size)) => {
                            s.state.lock().unwrap().size = size;
                            let _ = ready.send(Ok(()));
                            if let Err(e) = run_stream(fd, node, max_fps, s.clone(), stopped) {
                                eprintln!("airbridge: PipeWire stream ended: {e}");
                            }
                            {
                                let mut g = s.state.lock().unwrap();
                                g.closed = true;
                                g.frame = None;
                            }
                            s.ready.notify_all();
                        }
                        Err(e) => {
                            let _ = ready.send(Err(e));
                        }
                    }
                    // Nobody mirrors this computer any more: the desktop stops sharing the screen.
                    let _ = session.close().await;
                    eprintln!("airbridge: screen sharing ended");
                });
            })
            .map_err(|e| e.to_string())?;
        started.recv().map_err(|_| "the screen thread ended".to_string())??;
        Ok(PortalCapture { shared, stop })
    }

    pub fn size(&self) -> (usize, usize) {
        self.shared.state.lock().unwrap().size
    }

    /// Zero-copy handoff of the newest frame, if one has arrived.
    pub fn grab(&self) -> Option<Arc<FrameBuf>> {
        self.shared.state.lock().unwrap().frame.clone()
    }

    /// Waits up to `timeout` for a frame newer than `last_seq`, returning `(frame, new_seq)` atomically.
    pub fn grab_wait(&self, last_seq: u64, timeout: Duration) -> Option<(Arc<FrameBuf>, u64)> {
        let deadline = Instant::now() + timeout;
        let mut g = self.shared.state.lock().unwrap();
        loop {
            if g.seq != last_seq {
                if let Some(frame) = g.frame.as_ref() {
                    return Some((Arc::clone(frame), g.seq));
                }
            }
            if g.closed {
                return None;
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return None;
            };
            let (guard, res) = self.shared.ready.wait_timeout(g, rem).unwrap();
            g = guard;
            if res.timed_out() && g.seq == last_seq {
                return None;
            }
        }
    }

    /// How many frames the desktop has delivered so far: the same number means the same picture.
    pub fn seq(&self) -> u64 {
        self.shared.state.lock().unwrap().seq
    }
}

async fn start_portal(proxy: &Screencast<'_>, session: &ashpd::desktop::Session<'_, Screencast<'_>>) -> Result<(OwnedFd, u32, (usize, usize)), String> {
    let token = std::fs::read_to_string(token_path()).ok();
    proxy
        .select_sources(session, CursorMode::Embedded, SourceType::Monitor.into(), false, token.as_deref(), PersistMode::ExplicitlyRevoked)
        .await
        .map_err(|e| e.to_string())?;
    let streams = proxy.start(session, None).await.map_err(|e| e.to_string())?.response().map_err(|e| format!("not allowed: {e}"))?;
    if let Some(t) = streams.restore_token() {
        let _ = std::fs::create_dir_all(token_path().parent().unwrap());
        let _ = std::fs::write(token_path(), t);
    }
    let stream = streams.streams().first().ok_or("the desktop shared no screen")?;
    let size = stream.size().map(|(w, h)| (w.max(0) as usize, h.max(0) as usize)).unwrap_or((0, 0));
    let node = stream.pipe_wire_node_id();
    let fd = proxy.open_pipe_wire_remote(session).await.map_err(|e| e.to_string())?;
    Ok((fd, node, size))
}

struct StreamUserData {
    shared: Arc<Shared>,
    size: (usize, usize),
    rgbx: bool,
    /// Previously published frames returned for buffer reuse once consumers drop their Arcs.
    spares: Vec<Arc<FrameBuf>>,
}

impl StreamUserData {
    fn take_buffer(&mut self, need: usize) -> Vec<u8> {
        // Recycle any spare that is uniquely owned (no consumer reading it).
        if let Some(pos) = self.spares.iter().position(|a| Arc::strong_count(a) == 1) {
            let arc = self.spares.swap_remove(pos);
            if let Ok(mut fb) = Arc::try_unwrap(arc) {
                fb.data.resize(need, 0);
                return fb.data;
            }
        }
        vec![0u8; need]
    }

    fn return_spare(&mut self, old: Arc<FrameBuf>) {
        if self.spares.len() >= 3 {
            // Drop any uniquely-owned oldest spare first to keep memory bounded.
            self.spares.remove(0);
        }
        self.spares.push(old);
    }
}

/// Runs until `stop` says so, or the desktop ends the stream (the user stopped sharing from its panel).
fn run_stream(fd: OwnedFd, node: u32, max_fps: u32, shared: Arc<Shared>, stop: pw::channel::Receiver<()>) -> Result<(), pw::Error> {
    pw::init();
    let mainloop = pw::main_loop::MainLoop::new(None)?;
    let _stop = stop.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });
    let ended = mainloop.clone();
    let context = pw::context::Context::new(&mainloop)?;
    let core = context.connect_fd(fd, None)?;
    let stream = pw::stream::Stream::new(
        &core,
        "airbridge-screen",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )?;
    let init_size = shared.state.lock().unwrap().size;
    let ud = StreamUserData { shared, size: init_size, rgbx: false, spares: Vec::with_capacity(3) };
    let _listener = stream
        .add_local_listener_with_user_data(ud)
        .state_changed(move |_, ud, _, new| {
            if matches!(new, pw::stream::StreamState::Error(_) | pw::stream::StreamState::Unconnected) {
                eprintln!("airbridge: the desktop ended screen sharing: {new:?}");
                {
                    let mut g = ud.shared.state.lock().unwrap();
                    g.closed = true;
                    g.frame = None;
                }
                ud.shared.ready.notify_all();
                ended.quit();
            }
        })
        .param_changed(|_, ud, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let mut info = spa::param::video::VideoInfoRaw::default();
            if info.parse(param).is_ok() {
                let size = (info.size().width as usize, info.size().height as usize);
                let rgbx = matches!(info.format(), spa::param::video::VideoFormat::RGBx | spa::param::video::VideoFormat::RGBA);
                ud.size = size;
                ud.rgbx = rgbx;
                let mut g = ud.shared.state.lock().unwrap();
                g.size = size;
                g.rgbx = rgbx;
            }
        })
        .process(|stream, ud| {
            // Drain all queued PipeWire buffers and keep only the newest so stale frames are discarded immediately.
            let mut newest = None;
            while let Some(buf) = stream.dequeue_buffer() {
                newest = Some(buf);
            }
            let Some(mut buffer) = newest else { return };
            let datas = buffer.datas_mut();
            let Some(d) = datas.first_mut() else { return };
            let (size, raw_stride) = (d.chunk().size() as usize, d.chunk().stride().max(0) as usize);
            let Some(bytes) = d.data() else { return };
            let (w, h) = ud.size;
            let stride = if raw_stride == 0 { w * 4 } else { raw_stride };
            let need = stride.saturating_mul(h);
            if w == 0 || h == 0 || need == 0 || bytes.len() < need || size == 0 {
                return;
            }
            // Copy into a recycled buffer OUTSIDE the mutex, with zero RGB/BGR swizzle here.
            let mut px = ud.take_buffer(need);
            px.copy_from_slice(&bytes[..need]);
            let frame = Arc::new(FrameBuf { data: px, stride, width: w, height: h, rgbx: ud.rgbx });
            let prev = {
                let mut g = ud.shared.state.lock().unwrap();
                g.seq += 1;
                g.frame.replace(frame)
            };
            ud.shared.ready.notify_all();
            if let Some(old) = prev {
                ud.return_spare(old);
            }
        })
        .register()?;

    // Ask for raw, CPU-mapped frames in a 4-byte format capped at the requested software-encode frame rate.
    let obj = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(spa::param::format::FormatProperties::MediaType, Id, spa::param::format::MediaType::Video),
        spa::pod::property!(spa::param::format::FormatProperties::MediaSubtype, Id, spa::param::format::MediaSubtype::Raw),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRA,
            spa::param::video::VideoFormat::RGBx,
            spa::param::video::VideoFormat::RGBA
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle { width: 1920, height: 1080 },
            spa::utils::Rectangle { width: 1, height: 1 },
            spa::utils::Rectangle { width: 8192, height: 8192 }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: max_fps, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: max_fps, denom: 1 }
        ),
    );
    let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &spa::pod::Value::Object(obj))
        .map_err(|_| pw::Error::CreationFailed)?
        .0
        .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&values).ok_or(pw::Error::CreationFailed)?];
    stream.connect(spa::utils::Direction::Input, Some(node), pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS, &mut params)?;
    mainloop.run();
    Ok(())
}
