//! Wayland screen capture: the ScreenCast portal (xdg-desktop-portal) picks the monitor and opens a PipeWire remote;
//! a PipeWire stream on its own thread keeps the newest frame (BGRX, mapped memory) for [`PortalCapture::grab`].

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
    size: (usize, usize),
    /// The stream delivers R and B swapped (RGBx / RGBA).
    swap_rb: bool,
}

pub struct PortalCapture {
    shared: Arc<Mutex<Shared>>,
    // Keeping the session alive keeps the stream alive.
    _keep: std::thread::JoinHandle<()>,
}

impl PortalCapture {
    pub fn open() -> Result<PortalCapture, String> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        let (fd, node, size) = rt.block_on(start_portal())?;
        let shared = Arc::new(Mutex::new(Shared { size, ..Default::default() }));
        let s = shared.clone();
        let keep = std::thread::Builder::new()
            .name("pipewire".into())
            .spawn(move || {
                // The portal session lives as long as this runtime does.
                let _rt = rt;
                if let Err(e) = run_stream(fd, node, s) {
                    eprintln!("airbridge: PipeWire stream ended: {e}");
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(PortalCapture { shared, _keep: keep })
    }

    pub fn size(&self) -> (usize, usize) {
        self.shared.lock().unwrap().size
    }

    pub fn grab(&self) -> Option<(Vec<u8>, usize)> {
        let g = self.shared.lock().unwrap();
        g.frame.clone()
    }
}

async fn start_portal() -> Result<(OwnedFd, u32, (usize, usize)), String> {
    let proxy = Screencast::new().await.map_err(|e| format!("no ScreenCast portal: {e}"))?;
    let session = proxy.create_session().await.map_err(|e| e.to_string())?;
    let token = std::fs::read_to_string(token_path()).ok();
    proxy
        .select_sources(&session, CursorMode::Embedded, SourceType::Monitor.into(), false, token.as_deref(), PersistMode::ExplicitlyRevoked)
        .await
        .map_err(|e| e.to_string())?;
    let streams = proxy.start(&session, None).await.map_err(|e| e.to_string())?.response().map_err(|e| format!("not allowed: {e}"))?;
    if let Some(t) = streams.restore_token() {
        let _ = std::fs::create_dir_all(token_path().parent().unwrap());
        let _ = std::fs::write(token_path(), t);
    }
    let stream = streams.streams().first().ok_or("the desktop shared no screen")?;
    let size = stream.size().map(|(w, h)| (w.max(0) as usize, h.max(0) as usize)).unwrap_or((0, 0));
    let node = stream.pipe_wire_node_id();
    let fd = proxy.open_pipe_wire_remote(&session).await.map_err(|e| e.to_string())?;
    std::mem::forget(session); // ended with the process; closing it would stop the stream
    Ok((fd, node, size))
}

fn run_stream(fd: OwnedFd, node: u32, shared: Arc<Mutex<Shared>>) -> Result<(), pw::Error> {
    pw::init();
    let mainloop = pw::main_loop::MainLoop::new(None)?;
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
        })
        .register()?;

    // Ask for raw, CPU-mapped frames in a 4-byte format at any size and up to 60 fps.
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
            spa::utils::Fraction { num: 60, denom: 1 },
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
