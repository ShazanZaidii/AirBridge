//! Wayland screen capture: the ScreenCast portal (xdg-desktop-portal) picks the monitor and opens a PipeWire remote;
//! a PipeWire stream on its own thread keeps the newest frame (BGRX, mapped memory) for [`PortalCapture::grab`].
//! Dropping the capture ends the stream and closes the portal session, so the desktop stops sharing the screen (and
//! its "screen is being shared" indicator goes) as soon as nobody mirrors this computer (#37).

use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
use ashpd::desktop::PersistMode;
use pipewire as pw;
use pw::spa;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn token_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("airbridge/screencast.token")
}

#[derive(Default)]
struct Shared {
    /// Newest frame as BGRX, its stride, and size.
    frame: Option<(Vec<u8>, usize)>,
    /// Counts the frames the desktop delivered, so a grab can tell a new one from the one before.
    seq: u64,
    size: (usize, usize),
    /// The stream delivers R and B swapped (RGBx / RGBA).
    swap_rb: bool,
}

pub struct PortalCapture {
    shared: Arc<Mutex<Shared>>,
    /// Ends the stream; the thread then closes the portal session.
    stop: pw::channel::Sender<()>,
}

impl Drop for PortalCapture {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

impl PortalCapture {
    pub fn open() -> Result<PortalCapture, String> {
        let shared = Arc::new(Mutex::new(Shared::default()));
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
                            s.lock().unwrap().size = size;
                            let _ = ready.send(Ok(()));
                            if let Err(e) = run_stream(fd, node, s, stopped) {
                                eprintln!("airbridge: PipeWire stream ended: {e}");
                            }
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
        self.shared.lock().unwrap().size
    }

    pub fn grab(&self) -> Option<(Vec<u8>, usize)> {
        let g = self.shared.lock().unwrap();
        g.frame.clone()
    }

    /// How many frames the desktop has delivered so far: the same number means the same picture.
    pub fn seq(&self) -> u64 {
        self.shared.lock().unwrap().seq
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

/// Runs until `stop` says so, or the desktop ends the stream (the user stopped sharing from its panel).
fn run_stream(fd: OwnedFd, node: u32, shared: Arc<Mutex<Shared>>, stop: pw::channel::Receiver<()>) -> Result<(), pw::Error> {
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
    let _listener = stream
        .add_local_listener_with_user_data(shared)
        .state_changed(move |_, shared, _, new| {
            if matches!(new, pw::stream::StreamState::Error(_) | pw::stream::StreamState::Unconnected) {
                eprintln!("airbridge: the desktop ended screen sharing: {new:?}");
                shared.lock().unwrap().frame = None;
                ended.quit();
            }
        })
        .param_changed(|_, shared, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let mut info = spa::param::video::VideoInfoRaw::default();
            if info.parse(param).is_ok() {
                let mut g = shared.lock().unwrap();
                g.size = (info.size().width as usize, info.size().height as usize);
                g.swap_rb = matches!(info.format(), spa::param::video::VideoFormat::RGBx | spa::param::video::VideoFormat::RGBA);
            }
        })
        .process(|stream, shared| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let datas = buffer.datas_mut();
            let Some(d) = datas.first_mut() else { return };
            let (size, stride) = (d.chunk().size() as usize, d.chunk().stride().max(0) as usize);
            let Some(bytes) = d.data() else { return };
            let mut g = shared.lock().unwrap();
            let (w, h) = g.size;
            let stride = if stride == 0 { w * 4 } else { stride };
            if w == 0 || h == 0 || bytes.len() < stride * h || size == 0 {
                return;
            }
            let mut px = bytes[..stride * h].to_vec();
            if g.swap_rb {
                for p in px.chunks_exact_mut(4) {
                    p.swap(0, 2);
                }
            }
            g.frame = Some((px, stride));
            g.seq += 1;
        })
        .register()?;

    // Ask for raw, CPU-mapped frames in a 4-byte format at any size, up to 120 a second (the desktop sends at most its refresh).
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
            spa::utils::Fraction { num: 120, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 240, denom: 1 }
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
