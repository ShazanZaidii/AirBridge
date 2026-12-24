//! §2.3: advertise this host as `_airbridge._tcp` with TXT `v`, `id`, `name`, `plat`.

use protocol::consts::{PLATFORM, SERVICE_TYPE};
use mdns_sd::{ServiceDaemon, ServiceInfo};

pub struct Advert {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advert {
    pub fn start(id: &str, name: &str, port: u16) -> Result<Advert, mdns_sd::Error> {
        let daemon = ServiceDaemon::new()?;
        // Not on VPNs and bridges: a phone that resolves the tunnel's address can't reach it (#75).
        for n in crate::iface::virtual_names() {
            let _ = daemon.disable_interface(mdns_sd::IfKind::Name(n));
        }
        let host = format!("{}.local.", gethostname::gethostname().to_string_lossy().replace(' ', "-"));
        let txt = [("v", "2"), ("id", id), ("name", name), ("plat", PLATFORM)];
        let info = ServiceInfo::new(SERVICE_TYPE, name, &host, "", port, &txt[..])?.enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info)?;
        Ok(Advert { daemon, fullname })
    }
}

impl Drop for Advert {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}
