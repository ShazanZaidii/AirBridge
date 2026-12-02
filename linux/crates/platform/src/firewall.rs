//! Letting devices reach this computer through a firewall, the same way on every distribution: whichever of the two
//! common firewalls is installed (firewalld on Fedora/openSUSE, ufw on Ubuntu/Debian/Mint), opened through polkit's
//! `pkexec`, which asks for the password in the desktop's own dialog. No firewall installed: nothing to do.

use std::path::Path;
use std::process::Command;

/// The ports AirBridge uses: its own TCP range (§2.2) and mDNS for discovery (§2.3).
pub const TCP_PORTS: &str = "47632-47641";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firewall {
    Firewalld,
    Ufw,
    None,
}

/// Which firewall tool is installed (looked up on `PATH` and in the usual sbin folders).
pub fn detect() -> Firewall {
    let has = |name: &str| {
        let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        dirs.extend(["/usr/sbin", "/sbin", "/usr/bin"].map(Into::into));
        dirs.iter().any(|d| Path::new(d).join(name).is_file())
    };
    if has("firewall-cmd") {
        Firewall::Firewalld
    } else if has("ufw") {
        Firewall::Ufw
    } else {
        Firewall::None
    }
}

/// The shell command that opens AirBridge's ports, for this firewall.
pub fn command(fw: Firewall) -> Option<String> {
    match fw {
        Firewall::Firewalld => Some(format!(
            "firewall-cmd --permanent --add-port={}/tcp --add-service=mdns && firewall-cmd --reload",
            TCP_PORTS
        )),
        Firewall::Ufw => Some(format!("ufw allow {}/tcp && ufw allow 5353/udp", TCP_PORTS.replace('-', ":"))),
        Firewall::None => None,
    }
}

/// Runs [`command`] as root through polkit; true when it succeeded.
pub fn open(fw: Firewall) -> bool {
    let Some(cmd) = command(fw) else { return true };
    Command::new("pkexec").args(["sh", "-c", &cmd]).status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_per_firewall() {
        assert_eq!(
            command(Firewall::Firewalld).unwrap(),
            "firewall-cmd --permanent --add-port=47632-47641/tcp --add-service=mdns && firewall-cmd --reload"
        );
        assert_eq!(command(Firewall::Ufw).unwrap(), "ufw allow 47632:47641/tcp && ufw allow 5353/udp");
        assert_eq!(command(Firewall::None), None);
        assert!(open(Firewall::None), "no firewall: nothing to open");
    }
}
