using System;
using System.Collections.Concurrent;
using System.Linq;
using System.Text.Json.Nodes;
using System.Threading.Tasks;
using AirBridge.Net;
using Windows.ApplicationModel.Calls;
using Windows.Devices.Enumeration;

namespace AirBridge.Phone
{
    /// <summary>
    /// §13.4 Call audio on this PC: the PC becomes the phone's Bluetooth hands-free unit, the way Phone Link does it, and
    /// Windows then plays the call on the PC's speakers and sends its microphone (the default communications devices).
    /// The link is made only when the user answers here or picks "This PC" in the call's Audio menu, and dropped when the
    /// call ends, so calls answered on the phone stay on the phone. Needs package identity (the installer build, or the
    /// zip build's identity package) with the phoneLineTransportManagement capability, and the phone paired over Bluetooth.
    /// </summary>
    public static class CallAudio
    {
        public const string Cap = "call_audio";
        public const string InfoCap = "call_audio_info";

        /// <summary>What the phone told us (§13.4 call_audio_state).</summary>
        public sealed record PhoneBt(bool? On, string? Name, string? Headset);

        private static readonly ConcurrentDictionary<string, PhoneBt> Phones = new();
        private static PhoneLineTransportDevice? _linked;

        /// <summary>Hands-free needs Windows 10 2004+ and package identity (restricted capability).</summary>
        public static bool Supported =>
            Environment.OSVersion.Version.Build >= 19041 && PackageIdentity.Has;

        public static PhoneBt? State(string phone) => Phones.TryGetValue(phone, out var s) ? s : null;

        /// <summary>Pure rule (tests): can the PC offer to carry this phone's call right now, and if not, why.</summary>
        public static string? Blocker(bool supported, PhoneBt? s, string phoneName)
        {
            if (!supported) return Words.T("Calls through this PC need the installed AirBridge (Windows 10 2004 or later).");
            if (s == null) return null; // the phone hasn't said; try
            if (s.On == false) return Words.T("Bluetooth is off on {0}.", phoneName);
            if (!string.IsNullOrEmpty(s.Headset)) return Words.T("{0} is using {1}.", phoneName, s.Headset);
            return null;
        }

        public static void OnPeerReady(PeerInfo p)
        {
            if (!Supported || !p.Caps.Contains(InfoCap)) return;
            PeerBus.Send(p.Id, new JsonObject { ["t"] = "call_audio_hello", ["bt_name"] = Environment.MachineName });
        }

        public static void OnState(string phone, JsonObject m)
        {
            bool? on = m["bt"] is JsonValue v && v.TryGetValue(out bool b) ? b : null;
            string? S(string k) => m[k] is JsonValue x && x.TryGetValue(out string? s) && !string.IsNullOrWhiteSpace(s) ? s.Trim() : null;
            Phones[phone] = new PhoneBt(on, S("bt_name"), S("headset"));
        }

        public static void Forget(string phone) => Phones.TryRemove(phone, out _);

        /// <summary>Brings up the hands-free link to this phone. Returns null on success, or what to tell the user.</summary>
        public static async Task<string?> TakeAsync(string phone)
        {
            string name = PhoneNotifHub.PhoneName(phone);
            var s = State(phone);
            if (Blocker(Supported, s, name) is string why) return why;
            try
            {
                var devices = await DeviceInformation.FindAllAsync(PhoneLineTransportDevice.GetDeviceSelector(PhoneLineTransport.Bluetooth));
                var match = Pick(devices.Select(d => (d.Id, d.Name)).ToList(), s?.Name ?? name);
                if (match == null) return Words.T("Pair {0} with this PC over Bluetooth first (Settings › Bluetooth & devices).", name);
                var t = PhoneLineTransportDevice.FromId(match);
                var access = await t.RequestAccessAsync();
                if (access != Windows.Devices.Enumeration.DeviceAccessStatus.Allowed)
                    return Words.T("Windows didn't allow calls here. Settings › Privacy & security › Phone calls: allow apps to make phone calls.");
                if (!t.IsRegistered()) t.RegisterApp();
                bool ok = await t.ConnectAsync();
                if (!ok && !t.IsRegistered()) return Words.T("{0} didn't take this PC as its hands-free device. Try again.", name);
                _linked = t;
                Log.Info($"call audio: hands-free link to {match} (connected={ok})");
                return null;
            }
            catch (UnauthorizedAccessException)
            {
                return Words.T("Windows didn't allow calls here. Settings › Privacy & security › Phone calls: allow apps to make phone calls.");
            }
            catch (Exception ex)
            {
                Log.Warn($"call audio: {ex.Message}");
                return Words.T("Couldn't bring the call to this PC.");
            }
        }

        /// <summary>The call ended: let go, so the next call isn't pulled here unasked.</summary>
        public static void Release()
        {
            var t = _linked;
            _linked = null;
            if (t == null) return;
            // Unregister is only in newer Windows SDK projections than this build targets; call it where it exists.
            try { t.GetType().GetMethod("Unregister", Type.EmptyTypes)?.Invoke(t, null); }
            catch (Exception ex) { Log.Warn($"call audio release: {ex.Message}"); }
        }

        public static bool Linked => _linked != null;

        /// <summary>Pure (tests): the transport whose Bluetooth name matches the phone's, ignoring case and spacing.</summary>
        public static string? Pick(System.Collections.Generic.IReadOnlyList<(string id, string name)> devices, string phoneName)
        {
            static string N(string s) => string.Join(" ", s.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries)).ToLowerInvariant()
                .Replace('’', '\'');
            string want = N(phoneName);
            return devices.FirstOrDefault(d => N(d.name) == want).id
                ?? (devices.Count == 1 ? devices[0].id : null);
        }
    }
}
