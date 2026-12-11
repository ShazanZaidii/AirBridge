//! §13.4 call audio: this computer as the phone's Bluetooth hands-free unit, through BlueZ and PipeWire.
//!
//! BlueZ connects the hands-free profile to the phone (the phone is the Audio Gateway); PipeWire's `hfp_hf` role (on
//! by default) speaks the AT commands and, while the call's audio link is up, shows two nodes for it: a source with the
//! caller's voice and a sink for this computer's microphone. Two `pw-loopback`s join them to the default speakers and
//! microphone. Nothing here runs unless the user answers on this computer or picks it for the call's audio.

/// The phone's Hands-Free Audio Gateway service.
pub const HFP_AG: &str = "0000111f-0000-1000-8000-00805f9b34fb";

/// Pure (tests): Bluetooth names compare without case, spacing or curly apostrophes.
pub fn same_name(a: &str, b: &str) -> bool {
    let n = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().replace('\u{2019}', "'");
    !a.trim().is_empty() && n(a) == n(b)
}

/// Pure (tests): from `pw-dump` JSON, the call's two nodes for the phone at `addr` (`AA:BB:…`): (voice source, mic sink).
pub fn call_nodes(dump: &str, addr: &str) -> (Option<String>, Option<String>) {
    let want = addr.replace(':', "_").to_uppercase();
    let Ok(serde_json::Value::Array(objs)) = serde_json::from_str::<serde_json::Value>(dump) else { return (None, None) };
    let (mut src, mut sink) = (None, None);
    for o in &objs {
        if o.get("type").and_then(|t| t.as_str()) != Some("PipeWire:Interface:Node") {
            continue;
        }
        let Some(p) = o.pointer("/info/props") else { continue };
        let s = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("");
        let name = s("node.name");
        let ours = s("api.bluez5.address").replace(':', "_").to_uppercase() == want || name.to_uppercase().contains(&want);
        if !ours || !name.starts_with("bluez_") {
            continue;
        }
        // Only the voice link's nodes (SCO), never the phone's music (A2DP) ones.
        let profile = s("api.bluez5.profile");
        let codec = s("api.bluez5.codec").to_lowercase();
        let voice = profile.contains("headset") || profile.contains("gateway") || profile.contains("hfp") || profile.contains("hsp")
            || matches!(codec.as_str(), "cvsd" | "msbc" | "lc3_swb");
        if !voice {
            continue;
        }
        match s("media.class") {
            "Audio/Source" | "Stream/Output/Audio" if src.is_none() => src = Some(name.to_string()),
            "Audio/Sink" | "Stream/Input/Audio" if sink.is_none() => sink = Some(name.to_string()),
            _ => {}
        }
    }
    (src, sink)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::process::{Child, Command, Stdio};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue};

    fn on_path(cmd: &str) -> bool {
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
    }

    /// PipeWire's tools are here (BlueZ is checked when a call needs it).
    pub fn tools_present() -> bool {
        on_path("pw-loopback") && on_path("pw-dump")
    }

    /// A paired phone, found by its Bluetooth name.
    pub struct Phone {
        pub path: OwnedObjectPath,
        pub address: String,
    }

    type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

    pub async fn find(name: &str) -> Result<Phone, String> {
        let conn = zbus::Connection::system().await.map_err(|e| format!("system bus: {e}"))?;
        let om = zbus::Proxy::new(&conn, "org.bluez", "/", "org.freedesktop.DBus.ObjectManager").await.map_err(|e| e.to_string())?;
        let objs: Objects = om.call("GetManagedObjects", &()).await.map_err(|_| "Bluetooth (BlueZ) isn't running".to_string())?;
        for (path, ifaces) in objs {
            let Some(d) = ifaces.get("org.bluez.Device1") else { continue };
            let s = |k: &str| d.get(k).and_then(|v| String::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
            let paired = d.get("Paired").and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
            if paired && (same_name(&s("Alias"), name) || same_name(&s("Name"), name)) {
                return Ok(Phone { path, address: s("Address") });
            }
        }
        Err(format!("Pair {name} with this computer over Bluetooth first."))
    }

    async fn device(p: &Phone) -> Result<zbus::Proxy<'static>, String> {
        let conn = zbus::Connection::system().await.map_err(|e| e.to_string())?;
        zbus::Proxy::new(&conn, "org.bluez", p.path.clone(), "org.bluez.Device1").await.map_err(|e| e.to_string())
    }

    /// Brings up the hands-free link (the phone then lists this computer as an audio device for the call).
    pub async fn connect(p: &Phone) -> Result<(), String> {
        let d = device(p).await?;
        let r: zbus::Result<()> = d.call("ConnectProfile", &(HFP_AG,)).await;
        match r {
            Ok(()) => Ok(()),
            Err(e) if e.to_string().contains("AlreadyConnected") => Ok(()),
            Err(e) => Err(format!("The phone didn't take this computer as its hands-free device ({e}).")),
        }
    }

    pub async fn disconnect(p: &Phone) {
        if let Ok(d) = device(p).await {
            let _: zbus::Result<()> = d.call("DisconnectProfile", &(HFP_AG,)).await;
        }
    }

    /// The call's nodes now, if its audio link is up.
    pub fn nodes(address: &str) -> (Option<String>, Option<String>) {
        let out = Command::new("pw-dump").stderr(Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() => call_nodes(&String::from_utf8_lossy(&o.stdout), address),
            _ => (None, None),
        }
    }

    /// The caller's voice to the default speakers and the default microphone to the phone, while it lives.
    pub struct Bridge(Vec<Child>);

    impl Bridge {
        pub fn start(source: &str, sink: &str) -> Bridge {
            let spawn = |args: &[&str]| Command::new("pw-loopback").args(args).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
            let kids = [
                spawn(&["-n", "airbridge-call-in", "-C", source]),
                spawn(&["-n", "airbridge-call-out", "-P", sink]),
            ];
            Bridge(kids.into_iter().flatten().collect())
        }
    }

    impl Drop for Bridge {
        fn drop(&mut self) {
            for c in &mut self.0 {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(same_name("vivo T3 Pro 5G", "Vivo  t3 pro 5g"));
        assert!(same_name("Shazan’s Phone", "Shazan's Phone"));
        assert!(!same_name("", ""));
        assert!(!same_name("Pixel 9", "Pixel 9 Pro"));
    }

    #[test]
    fn finds_the_voice_nodes_only() {
        let dump = r#"[
          {"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"bluez_output.3C_A8_0A_23_23_D4.1","media.class":"Audio/Sink","api.bluez5.address":"3C:A8:0A:23:23:D4","api.bluez5.profile":"a2dp-source","api.bluez5.codec":"sbc"}}},
          {"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"bluez_input.3C_A8_0A_23_23_D4.0","media.class":"Audio/Source","api.bluez5.address":"3C:A8:0A:23:23:D4","api.bluez5.profile":"audio-gateway","api.bluez5.codec":"cvsd"}}},
          {"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"bluez_output.3C_A8_0A_23_23_D4.0","media.class":"Audio/Sink","api.bluez5.address":"3C:A8:0A:23:23:D4","api.bluez5.profile":"audio-gateway","api.bluez5.codec":"cvsd"}}},
          {"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"alsa_output.pci","media.class":"Audio/Sink"}}},
          {"type":"PipeWire:Interface:Port","info":{}}
        ]"#;
        let (src, sink) = call_nodes(dump, "3C:A8:0A:23:23:D4");
        assert_eq!(src.as_deref(), Some("bluez_input.3C_A8_0A_23_23_D4.0"));
        assert_eq!(sink.as_deref(), Some("bluez_output.3C_A8_0A_23_23_D4.0"));
        assert_eq!(call_nodes(dump, "11:22:33:44:55:66"), (None, None));
        assert_eq!(call_nodes("not json", "3C:A8:0A:23:23:D4"), (None, None));
    }
}
