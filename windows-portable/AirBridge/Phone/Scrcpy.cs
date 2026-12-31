using System;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using System.Text.Json.Nodes;

namespace AirBridge.Phone
{
    /// <summary>
    /// Pro mirroring (docs/protocol.md 8.9), the pure parts, the same as the Mac's and Linux's: the scrcpy wire format
    /// pinned to the bundled server (5.0.1), adb's answers, the phone's mDNS service names, and the mirror window's input
    /// (ptr_abs, ptr_btn, ptr_scroll, key, action) as scrcpy control messages. No I/O, so AirBridge.MirrorTests checks it.
    /// </summary>
    public static class Scrcpy
    {
        public const string Version = "5.0.1";
        public const string ServerFile = "scrcpy-server-v5.0.1";
        public const string DevicePath = "/data/local/tmp/airbridge-scrcpy-server-5.0.1.jar";
        public const int DeviceNameLength = 64, HeaderSize = 12, MaxPacket = 32 << 20;
        public const uint CodecH264 = 0x6832_3634;

        public static string SocketName(uint scid) => $"scrcpy_{scid & 0x7FFF_FFFF:x8}";

        public static string ServerCommand(uint scid, int maxSize, int bitRate, int maxFps = 60) =>
            $"CLASSPATH={DevicePath} app_process / com.genymobile.scrcpy.Server {Version} " + string.Join(" ", new[]
            {
                $"scid={scid & 0x7FFF_FFFF:x8}", "log_level=info", "tunnel_forward=true", "video=true", "audio=false", "control=true",
                "video_codec=h264", $"max_size={maxSize}", $"video_bit_rate={bitRate}", $"max_fps={maxFps}", "stay_awake=true",
                "clipboard_autosync=true", "power_off_on_close=false", "downsize_on_error=true", "cleanup=true", "power_on=true",
                "send_device_meta=true", "send_frame_meta=true", "send_dummy_byte=true", "send_stream_meta=true",
            });

        public static uint Be32(ReadOnlySpan<byte> b, int i) => (uint)(b[i] << 24 | b[i + 1] << 16 | b[i + 2] << 8 | b[i + 3]);
        public static ulong Be64(ReadOnlySpan<byte> b, int i) => (ulong)Be32(b, i) << 32 | Be32(b, i + 4);

        /// <summary>A 12-byte video header: a new session (Width, Height) or a media packet of Size bytes.</summary>
        public readonly record struct Header(bool Session, int Width, int Height, ulong Pts, bool Config, bool Key, int Size);

        public static Header? ParseHeader(ReadOnlySpan<byte> b)
        {
            if (b.Length < HeaderSize) return null;
            if ((b[0] & 0x80) != 0) return new Header(true, (int)Be32(b, 4), (int)Be32(b, 8), 0, false, false, 0);
            ulong v = Be64(b, 0);
            bool config = (v & (1UL << 62)) != 0;
            return new Header(false, 0, 0, config ? 0 : v & ((1UL << 61) - 1), config, (v & (1UL << 61)) != 0, (int)Be32(b, 8));
        }

        /// <summary>Video packets to access units: a config packet (SPS/PPS) is held and prepended to the next one.</summary>
        public sealed class Assembler
        {
            private byte[]? _config;
            /// <summary>An access unit (data, pts, key) or null (held config, or a session header: see the header).</summary>
            public (byte[] Data, ulong Pts, bool Key)? Packet(Header h, byte[] payload)
            {
                if (h.Session) return null;
                if (h.Config) { _config = payload; return null; }
                if (_config == null) return (payload, h.Pts, h.Key);
                var all = new byte[_config.Length + payload.Length];
                _config.CopyTo(all, 0); payload.CopyTo(all, _config.Length);
                _config = null;
                return (all, h.Pts, h.Key);
            }
        }

        /// <summary>The AirBridge video frame (0x03, pts, flags, Annex-B) the mirror session already decodes.</summary>
        public static byte[] AirBridgeFrame(ulong pts, bool key, byte[] annexB)
        {
            var f = new byte[10 + annexB.Length];
            f[0] = 0x03;
            for (int i = 0; i < 8; i++) f[1 + i] = (byte)(pts >> (56 - 8 * i));
            f[9] = (byte)((key ? 1 : 0) | (key ? 2 : 0));
            annexB.CopyTo(f, 10);
            return f;
        }

        // ------------------------------------------------------------------ control messages (PC -> phone)

        public const byte KeyDown = 0, KeyUp = 1, MotionDown = 0, MotionUp = 1, MotionMove = 2;
        private const ulong PointerFinger = ulong.MaxValue - 1;
        private const int InjectTextMax = 300, MessageMax = 1 << 18;

        private static void Put16(List<byte> d, ushort v) { d.Add((byte)(v >> 8)); d.Add((byte)v); }
        private static void Put32(List<byte> d, uint v) { for (int s = 24; s >= 0; s -= 8) d.Add((byte)(v >> s)); }
        private static void Put64(List<byte> d, ulong v) { for (int s = 56; s >= 0; s -= 8) d.Add((byte)(v >> s)); }
        private static void PutString(List<byte> d, string s, int max)
        {
            var u = Encoding.UTF8.GetBytes(s);
            int len = Math.Min(u.Length, max);
            if (len < u.Length) while (len > 0 && (u[len] & 0xC0) == 0x80) len--;
            Put32(d, (uint)len);
            d.AddRange(u.Take(len));
        }
        private static ushort U16fp(float f) { uint u = (uint)(Math.Clamp(f, 0, 1) * 65536); return u >= 0xFFFF ? (ushort)0xFFFF : (ushort)u; }
        private static short I16fp(float f) { int i = (int)(Math.Clamp(f, -1, 1) * 32768); return i >= 0x7FFF ? (short)0x7FFF : (short)i; }

        public static byte[] Keycode(byte action, uint keycode, uint repeat, uint meta)
        { var d = new List<byte> { 0, action }; Put32(d, keycode); Put32(d, repeat); Put32(d, meta); return d.ToArray(); }
        public static byte[] Text(string s) { var d = new List<byte> { 1 }; PutString(d, s, InjectTextMax); return d.ToArray(); }
        public static byte[] Touch(byte action, int x, int y, int w, int h)
        {
            var d = new List<byte> { 2, action };
            Put64(d, PointerFinger); Put32(d, (uint)x); Put32(d, (uint)y); Put16(d, (ushort)Math.Min(w, 65535)); Put16(d, (ushort)Math.Min(h, 65535));
            Put16(d, U16fp(action == MotionUp ? 0 : 1)); Put32(d, 0); Put32(d, 0);
            return d.ToArray();
        }
        public static byte[] Scroll(int x, int y, int w, int h, float hs, float vs)
        {
            var d = new List<byte> { 3 };
            Put32(d, (uint)x); Put32(d, (uint)y); Put16(d, (ushort)Math.Min(w, 65535)); Put16(d, (ushort)Math.Min(h, 65535));
            Put16(d, (ushort)I16fp(Math.Clamp(hs / 16, -1, 1))); Put16(d, (ushort)I16fp(Math.Clamp(vs / 16, -1, 1))); Put32(d, 0);
            return d.ToArray();
        }
        public static byte[] BackOrScreenOn(byte action) => new byte[] { 4, action };
        public static readonly byte[] ExpandNotifications = { 5 }, ExpandSettings = { 6 }, Rotate = { 11 }, ResetVideo = { 17 };
        /// <summary>0 none, 1 copy, 2 cut.</summary>
        public static byte[] GetClipboard(byte copyKey) => new byte[] { 8, copyKey };
        public static byte[] SetClipboard(ulong seq, string text, bool paste)
        { var d = new List<byte> { 9 }; Put64(d, seq); d.Add((byte)(paste ? 1 : 0)); PutString(d, text, MessageMax - 14); return d.ToArray(); }

        /// <summary>Phone -> PC messages on the control socket: the phone's clipboard texts.</summary>
        public sealed class DeviceMessages
        {
            private readonly List<byte> _buf = new();
            public bool Failed { get; private set; }
            public List<string> Feed(ReadOnlySpan<byte> chunk)
            {
                var out_ = new List<string>();
                if (Failed) return out_;
                _buf.AddRange(chunk.ToArray());
                while (_buf.Count > 0)
                {
                    var b = _buf.ToArray();
                    int used;
                    switch (b[0])
                    {
                        case 0 when b.Length >= 5:
                            int len = (int)Be32(b, 1);
                            if (len > MessageMax) { Failed = true; return out_; }
                            if (b.Length < 5 + len) return out_;
                            out_.Add(Encoding.UTF8.GetString(b, 5, len));
                            used = 5 + len; break;
                        case 1 when b.Length >= 9: used = 9; break;
                        case 2 when b.Length >= 5:
                            int l2 = b[3] << 8 | b[4];
                            if (b.Length < 5 + l2) return out_;
                            used = 5 + l2; break;
                        case <= 2: return out_;
                        default: Failed = true; return out_;
                    }
                    _buf.RemoveRange(0, used);
                }
                return out_;
            }
        }

        // ------------------------------------------------------------------ adb's answers

        public static string FirstLine(string s) => (s.Split('\n').FirstOrDefault() ?? "").Trim();
        public static string HostPort(string host, int port) => host.Contains(':') ? $"[{host}]:{port}" : $"{host}:{port}";

        /// <summary>Paired: (true, guid) ; else (false, why).</summary>
        public static (bool Ok, string? GuidOrWhy) ParsePair(string o)
        {
            string s = o.ToLowerInvariant();
            if (s.Contains("successfully paired"))
            {
                int i = o.IndexOf("[guid=", StringComparison.Ordinal);
                if (i < 0) return (true, null);
                int e = o.IndexOf(']', i);
                return (true, e > i ? o[(i + 6)..e] : null);
            }
            if (s.Contains("wrong password")) return (false, "wrong code");
            if (s.Contains("connection refused") || s.Contains("no route") || s.Contains("timed out")) return (false, "the phone closed the pairing screen");
            return (false, FirstLine(o));
        }

        /// <summary>null = connected; else a plain sentence about why not.</summary>
        public static string? ParseConnect(string o)
        {
            string s = o.ToLowerInvariant();
            if (s.Contains("connected to") && !s.Contains("failed") && !s.Contains("cannot")) return null;
            if (s.Contains("failed to authenticate") || s.Contains("unauthorized")) return Words.T("The phone no longer trusts this PC. Set up Pro mirroring again.");
            if (s.Contains("connection refused")) return Words.T("Wireless debugging is off on the phone. Turn it on in Developer options, then try again.");
            if (s.Contains("no route") || s.Contains("unreachable")) return Words.T("The phone isn't on this Wi-Fi.");
            if (s.Contains("timed out")) return Words.T("The phone took too long to answer. Check Wi-Fi, then try again.");
            return FirstLine(o);
        }

        public static string? ServerFailure(string line)
        {
            if (line.Contains("does not match the client") || line.Contains("ClassNotFoundException") || line.Contains("Unable to open zip") || line.Contains("No such file"))
                return Words.T("The mirroring helper on the phone is out of date. Try again to replace it.");
            int i = line.IndexOf("ERROR:", StringComparison.Ordinal);
            return i < 0 ? null : Words.T("The phone couldn't start screen capture (") + line[(i + 6)..].Trim() + ").";
        }

        /// <summary>One adb mDNS service from <c>adb mdns services</c>.</summary>
        public sealed record Service(string Name, bool Pairing, string Host, int Port)
        {
            public string? Serial => SerialOf(Name);
        }

        /// <summary>"adb-R5CR10ABCDE-qqLBvB" -> "R5CR10ABCDE".</summary>
        public static string? SerialOf(string name)
        {
            if (!name.StartsWith("adb-", StringComparison.Ordinal)) return null;
            string rest = name[4..];
            int d = rest.LastIndexOf('-');
            string s = d < 0 ? rest : rest[..d];
            return s.Length == 0 ? null : s;
        }

        public static List<Service> ParseMdns(string o)
        {
            var list = new List<Service>();
            foreach (var line in o.Split('\n'))
            {
                var p = line.Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
                if (p.Length < 3) continue;
                bool pairing = p[1].Contains("_adb-tls-pairing");
                if (!pairing && !p[1].Contains("_adb-tls-connect")) continue;
                int c = p[2].LastIndexOf(':');
                if (c <= 0 || !int.TryParse(p[2][(c + 1)..], out int port)) continue;
                list.Add(new Service(p[0], pairing, p[2][..c].Trim('[', ']'), port));
            }
            return list;
        }

        public static Service? Match(IReadOnlyList<Service> list, string? serial, string? ip, bool allowSingle) =>
            (serial != null ? list.FirstOrDefault(s => s.Serial == serial) : null)
            ?? (ip != null ? list.FirstOrDefault(s => s.Host == ip) : null)
            ?? (allowSingle && list.Count == 1 ? list[0] : null);

        public static (int W, int H, int Density) ParseWm(string s)
        {
            int w = 0, h = 0, d = 0, ow = 0, oh = 0, od = 0;
            foreach (var raw in s.Split('\n'))
            {
                int c = raw.IndexOf(':');
                if (c < 0) continue;
                string k = raw[..c].Trim().ToLowerInvariant(), v = raw[(c + 1)..].Trim();
                if (k.EndsWith("size"))
                {
                    var p = v.Split('x');
                    if (p.Length == 2 && int.TryParse(p[0], out int a) && int.TryParse(p[1], out int b)) { if (k.StartsWith("override")) { ow = a; oh = b; } else { w = a; h = b; } }
                }
                else if (k.EndsWith("density") && int.TryParse(v, out int x)) { if (k.StartsWith("override")) od = x; else d = x; }
            }
            return (ow > 0 ? ow : w, oh > 0 ? oh : h, od > 0 ? od : d);
        }

        public static string? NormalizeCode(string s)
        {
            var digits = new string(s.Where(char.IsAsciiDigit).ToArray());
            bool others = s.Any(c => !char.IsAsciiDigit(c) && c != ' ' && c != '-');
            return digits.Length == 6 && !others ? digits : null;
        }

        // ------------------------------------------------------------------ Android keys

        public static class Android
        {
            public const uint Home = 3, Back = 4, VolUp = 24, VolDown = 25, Search = 84, MediaPlayPause = 85, MediaNext = 87, MediaPrev = 88,
                Sysrq = 120, VolMute = 164, AppSwitch = 187, Assist = 219, BrightnessDown = 220, BrightnessUp = 221, Sleep = 223, AllApps = 284, Paste = 279;
            public const uint MetaShift = 0x41, MetaAlt = 0x12, MetaCtrl = 0x3000, MetaCaps = 0x100000;

            public static uint? Keycode(int hid) => hid switch
            {
                >= 0x04 and <= 0x1D => 29u + (uint)(hid - 0x04),
                >= 0x1E and <= 0x26 => 8u + (uint)(hid - 0x1E),
                0x27 => 7, 0x28 => 66, 0x29 => 111, 0x2A => 67, 0x2B => 61, 0x2C => 62, 0x2D => 69, 0x2E => 70, 0x2F => 71, 0x30 => 72,
                0x31 or 0x32 or 0x64 => 73, 0x33 => 74, 0x34 => 75, 0x35 => 68, 0x36 => 55, 0x37 => 56, 0x38 => 76, 0x39 => 115,
                >= 0x3A and <= 0x45 => 131u + (uint)(hid - 0x3A),
                0x46 => Sysrq, 0x47 => 116, 0x48 => 121, 0x49 => 124, 0x4A => 122, 0x4B => 92, 0x4C => 112, 0x4D => 123, 0x4E => 93,
                0x4F => 22, 0x50 => 21, 0x51 => 20, 0x52 => 19, 0x53 => 143, 0x54 => 154, 0x55 => 155, 0x56 => 156, 0x57 => 157, 0x58 => 160,
                >= 0x59 and <= 0x61 => 145u + (uint)(hid - 0x59),
                0x62 => 144, 0x63 => 158, 0x65 => 82, 0x67 => 161, 0x7F => VolMute, 0x80 => VolUp, 0x81 => VolDown,
                0xE0 => 113, 0xE1 => 59, 0xE2 => 57, 0xE3 => 117, 0xE4 => 114, 0xE5 => 60, 0xE6 => 58, 0xE7 => 118,
                _ => null,
            };
            public static bool IsModifier(int hid) => hid is >= 0xE0 and <= 0xE7 or 0x39;
            /// <summary>8.3 mods -> meta state (Ctrl and the Windows key both mean Ctrl: Android's shortcut key).</summary>
            public static uint Meta(int mods) => ((mods & 1) != 0 ? MetaShift : 0) | ((mods & (2 | 8)) != 0 ? MetaCtrl : 0) | ((mods & 4) != 0 ? MetaAlt : 0) | ((mods & 16) != 0 ? MetaCaps : 0);
        }

        // ------------------------------------------------------------------ the window's input

        /// <summary>The mirror window's input as scrcpy controls: a click is a real finger, scrolls at the pointer,
        /// printable keys as text, the rest as key codes; Ctrl/Win+C/X/V sync the clipboard; Esc is Back.</summary>
        public sealed class Input
        {
            public int FrameW, FrameH, PhysicalLong, Density;
            public const double WindowGain = 1.6;
            private double _x = 0.5, _y = 0.5;
            private bool _touching;
            private readonly Dictionary<int, (uint Key, uint Meta, uint Repeats)> _held = new();
            private readonly HashSet<int> _swallowed = new();
            private ulong _clipSeq = 1;
            private bool HasFrame => FrameW > 0 && FrameH > 0;

            public List<byte[]> SetFrame(int w, int h)
            {
                var o = new List<byte[]>();
                if (_touching) { o.Add(TouchNow(MotionUp)); _touching = false; }
                FrameW = w; FrameH = h;
                return o;
            }

            private (int X, int Y) Px()
            {
                double w = Math.Max(1, FrameW), h = Math.Max(1, FrameH);
                return ((int)Math.Min(w - 1, Math.Floor(_x * w)), (int)Math.Min(h - 1, Math.Floor(_y * h)));
            }
            private byte[] TouchNow(byte a) { var p = Px(); return Touch(a, p.X, p.Y, FrameW, FrameH); }
            private static List<byte[]> Press(uint k, uint meta = 0) => new() { Keycode(KeyDown, k, 0, meta), Keycode(KeyUp, k, 0, meta) };
            private List<byte[]> PasteNow(Func<string?> paste)
            {
                string? t = paste();
                if (string.IsNullOrEmpty(t)) return Press(Android.Paste);
                _clipSeq++;
                return new() { SetClipboard(_clipSeq, t, true) };
            }

            private static double? Num(JsonObject m, string k) =>
                m[k] is JsonValue v && v.GetValueKind() == System.Text.Json.JsonValueKind.Number
                && double.TryParse(v.ToJsonString(), System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out double d) ? d : null;
            private static bool Bool(JsonObject m, string k) => m[k] is JsonValue v && v.TryGetValue(out bool b) && b;
            private static string? Str(JsonObject m, string k) => m[k] is JsonValue v && v.TryGetValue(out string? s) ? s : null;

            public List<byte[]> Translate(JsonObject m, Func<string?> paste)
            {
                switch (Str(m, "t"))
                {
                    case "ptr_abs":
                        if (Num(m, "x") is not double nx || Num(m, "y") is not double ny) return new();
                        _x = Math.Clamp(nx, 0, 1); _y = Math.Clamp(ny, 0, 1);
                        return _touching && HasFrame ? new() { TouchNow(MotionMove) } : new();
                    case "ptr_btn":
                        if ((Num(m, "b") ?? 0) != 0 || !HasFrame) return new();
                        bool down = Bool(m, "down");
                        if (down == _touching) return new();
                        _touching = down;
                        return new() { TouchNow(down ? MotionDown : MotionUp) };
                    case "ptr_scroll":
                    {
                        if (!HasFrame || _touching) return new();
                        double dx = Num(m, "dx") ?? 0, dy = Num(m, "dy") ?? 0;
                        float hs, vs;
                        if (Bool(m, "px"))
                        {
                            double videoLong = Math.Max(1, Math.Max(FrameW, FrameH));
                            double phys = PhysicalLong > 0 ? PhysicalLong : videoLong, dens = Density > 0 ? Density : 440;
                            double k = WindowGain * (phys / videoLong) / (64.0 * dens / 160);
                            hs = (float)(dx * k); vs = (float)(-dy * k);
                        }
                        else { hs = (float)dx; vs = (float)-dy; }
                        if (hs == 0 && vs == 0) return new();
                        var p = Px();
                        return new() { Scroll(p.X, p.Y, FrameW, FrameH, Math.Clamp(hs, -16, 16), Math.Clamp(vs, -16, 16)) };
                    }
                    case "key": return Key(m, paste);
                    case "action": return Action(Str(m, "name") ?? "", paste);
                    default: return new();
                }
            }

            public List<byte[]> ReleaseAll()
            {
                var o = new List<byte[]>();
                if (_touching && HasFrame) o.Add(TouchNow(MotionUp));
                _touching = false;
                foreach (var k in _held.OrderBy(x => x.Key)) o.Add(Keycode(KeyUp, k.Value.Key, 0, k.Value.Meta));
                _held.Clear(); _swallowed.Clear();
                return o;
            }

            private List<byte[]> Key(JsonObject m, Func<string?> paste)
            {
                if (Num(m, "hid") is not double hd) return new();
                int hid = (int)hd, mods = (int)(Num(m, "mods") ?? 0);
                bool down = Bool(m, "down"), rep = Bool(m, "rep");
                if (!down)
                {
                    if (_swallowed.Remove(hid)) return new();
                    return _held.Remove(hid, out var k) ? new() { Keycode(KeyUp, k.Key, 0, k.Meta) } : new();
                }
                if (Android.IsModifier(hid)) return new();
                if (Str(m, "text") is { Length: > 0 } text && (mods & (2 | 8)) == 0) { _swallowed.Add(hid); return new() { Text(text) }; }
                bool cmd = (mods & (2 | 8)) != 0, alt = (mods & 4) != 0;
                if (cmd && !rep)
                {
                    if (hid == 0x06) { _swallowed.Add(hid); return new() { GetClipboard(1) }; }
                    if (hid == 0x1B) { _swallowed.Add(hid); return new() { GetClipboard(2) }; }
                    if (hid == 0x19) { _swallowed.Add(hid); return PasteNow(paste); }
                }
                uint meta = Android.Meta(mods), key;
                if (hid == 0x29) { key = Android.Back; meta = 0; }
                else if (alt && hid is 0x4F or 0x50 or 0x2A or 0x4C)
                {
                    if (Android.Keycode(hid) is not uint k2) return new();
                    key = k2; meta = (meta & ~Android.MetaAlt) | Android.MetaCtrl;
                }
                else if (Android.Keycode(hid) is uint k3) key = k3;
                else return new();
                if (rep && _held.TryGetValue(hid, out var h))
                {
                    h.Repeats++; _held[hid] = h;
                    return new() { Keycode(KeyDown, h.Key, h.Repeats, h.Meta) };
                }
                var o = new List<byte[]>();
                if (_held.TryGetValue(hid, out var old)) o.Add(Keycode(KeyUp, old.Key, 0, old.Meta));
                _held[hid] = (key, meta, 0);
                o.Add(Keycode(KeyDown, key, 0, meta));
                return o;
            }

            private List<byte[]> Action(string name, Func<string?> paste) => name switch
            {
                "back" => new() { BackOrScreenOn(KeyDown), BackOrScreenOn(KeyUp) },
                "home" => Press(Android.Home),
                "recents" or "mission_control" or "app_expose" or "last_app" => Press(Android.AppSwitch),
                "app_drawer" => Press(Android.AllApps),
                "notifications" => new() { ExpandNotifications },
                "quick_settings" => new() { ExpandSettings },
                "vol_up" => Press(Android.VolUp), "vol_down" => Press(Android.VolDown), "vol_mute" => Press(Android.VolMute),
                "brightness_up" => Press(Android.BrightnessUp), "brightness_down" => Press(Android.BrightnessDown),
                "media_play_pause" => Press(Android.MediaPlayPause), "media_next" => Press(Android.MediaNext), "media_prev" => Press(Android.MediaPrev),
                "assistant" => Press(Android.Assist), "spotlight" => Press(Android.Search), "lock" => Press(Android.Sleep),
                "screenshot" => Press(Android.Sysrq), "rotate" => new() { Rotate }, "copy" => new() { GetClipboard(1) },
                "paste" => PasteNow(paste),
                _ => new(),
            };
        }
    }
}
