//! Which of this computer's addresses other devices on the Wi-Fi can reach (§2.3, §2.4). A VPN (WireGuard, OpenVPN,
//! Tailscale, ZeroTier) or a container bridge often carries the default route, so the route alone points at an address
//! the phone can't reach (#75: `wgtun2` 10.123.0.52 in the QR instead of Wi-Fi's 192.168.0.15). Those are left out
//! of the pairing QR and of mDNS.

use std::net::Ipv4Addr;

/// Interfaces that are never the local network: tunnels, VPNs and virtual bridges.
pub fn is_virtual(name: &str) -> bool {
    const PREFIXES: [&str; 19] = [
        "wg", "tun", "tap", "tailscale", "zt", "docker", "br-", "veth", "virbr", "vmnet", "vboxnet", "lxc", "lxd", "cni", "flannel",
        "ppp", "nordlynx", "proton", "mullvad",
    ];
    let n = name.to_ascii_lowercase();
    n == "lo" || PREFIXES.iter().any(|p| n.starts_with(p)) || n.contains("vpn")
}

fn private(a: Ipv4Addr) -> bool {
    a.is_private() && !a.is_link_local()
}

/// The address to show and to put in the pairing link: the default route's, unless that is a VPN; else the first private
/// address of a real interface (wired before others, by name order).
pub fn pick(addrs: &[(String, Ipv4Addr)], route: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    let real: Vec<&(String, Ipv4Addr)> = addrs.iter().filter(|(n, a)| !is_virtual(n) && !a.is_loopback() && !a.is_link_local()).collect();
    if let Some(r) = route {
        if real.iter().any(|(_, a)| *a == r) {
            return Some(r);
        }
    }
    let mut lan: Vec<&&(String, Ipv4Addr)> = real.iter().filter(|(_, a)| private(*a)).collect();
    lan.sort_by(|a, b| a.0.cmp(&b.0));
    lan.first().map(|(_, a)| *a).or_else(|| real.first().map(|(_, a)| *a))
}

/// This computer's IPv4 addresses by interface name (up interfaces only, as the system lists them).
pub fn ipv4_addrs() -> Vec<(String, Ipv4Addr)> {
    if_addrs::get_if_addrs()
        .map(|l| l.into_iter().filter_map(|i| match i.ip() { std::net::IpAddr::V4(a) => Some((i.name, a)), _ => None }).collect())
        .unwrap_or_default()
}

/// The interface a packet to the Internet would leave from (connecting a UDP socket sends nothing).
pub fn route_ipv4() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(a) => Some(a),
        _ => None,
    }
}

/// The address other devices on this network can reach this computer at, if it has one.
pub fn lan_ipv4() -> Option<Ipv4Addr> {
    pick(&ipv4_addrs(), route_ipv4())
}

/// The interfaces mDNS should stay off (VPNs, tunnels, bridges), by name.
pub fn virtual_names() -> Vec<String> {
    let mut v: Vec<String> = ipv4_addrs().into_iter().map(|(n, _)| n).filter(|n| is_virtual(n) && n != "lo").collect();
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn a_vpn_on_the_default_route_is_passed_over() {
        let l = vec![("lo".into(), a("127.0.0.1")), ("wlp1s0".into(), a("192.168.0.15")), ("wgtun2".into(), a("10.123.0.52"))];
        assert_eq!(pick(&l, Some(a("10.123.0.52"))), Some(a("192.168.0.15")), "#75: Wi-Fi, not the WireGuard tunnel");
        assert_eq!(pick(&l, Some(a("192.168.0.15"))), Some(a("192.168.0.15")));
        assert_eq!(pick(&l, None), Some(a("192.168.0.15")));
    }

    #[test]
    fn what_counts_as_virtual() {
        for n in ["wg0", "wgtun2", "tun0", "tailscale0", "ztabcdef", "docker0", "br-1a2b", "veth9", "virbr0", "proton0", "myvpn"] {
            assert!(is_virtual(n), "{n}");
        }
        for n in ["wlp1s0", "eth0", "enp3s0", "wlan0", "eno1"] {
            assert!(!is_virtual(n), "{n}");
        }
    }

    #[test]
    fn only_a_vpn_still_gives_something() {
        let l = vec![("tailscale0".into(), a("100.101.1.2"))];
        assert_eq!(pick(&l, Some(a("100.101.1.2"))), None, "no real interface: nothing to put in the QR");
    }
}
