using System;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using System.Text.Json.Nodes;

namespace AirBridge.Phone
{
    /// <summary>
    /// An iPhone's own notifications and calls over Bluetooth (docs/protocol.md 17.1), the way a smartwatch gets them:
    /// Apple Notification Center Service. The pure half: bytes in, bytes to write and 13 messages out, so the rest of the
    /// app shows them exactly like an Android phone's. The same logic as linux/crates/features/src/ancs.rs.
    /// </summary>
    public sealed class Ancs
    {
        public static readonly Guid Service = new("7905f431-b5ce-4e99-a40f-4b1e122d00d0");
        public static readonly Guid NotificationSource = new("9fbf120d-6301-42d9-8c58-25e699a21dbd");
        public static readonly Guid ControlPoint = new("69d1d8f3-45e1-49a8-9821-9bbdfdaad9d9");
        public static readonly Guid DataSource = new("22eac6e9-24d6-4bb5-be44-b36ace7c7bfb");

        private const byte Silent = 1, PreExisting = 4, Positive = 8, Negative = 16;
        private const byte IncomingCall = 1, ActiveCall = 12; // 12: sent by iOS 13 and later while a call is on

        /// <summary>One of the two: bytes for the control point, or a message to handle as if the iPhone had sent it.</summary>
        public readonly record struct Out(byte[]? Write, JsonObject? Message);

        private sealed class Item
        {
            public byte Flags, Category;
            public Dictionary<byte, string> Attrs = new();
            public bool Shown;
            public string this[byte k] => Attrs.TryGetValue(k, out var s) ? s.Trim() : "";
        }

        private readonly record struct Ask(uint Uid, string? App);

        private readonly Dictionary<uint, Item> _items = new();
        private readonly Dictionary<string, string> _apps = new();
        private readonly LinkedList<Ask> _waiting = new();
        private Ask? _asked;
        private readonly List<byte> _buf = new();

        public static IEnumerable<JsonObject> Hello()
        {
            yield return new JsonObject { ["t"] = "notif_state", ["notifs"] = true, ["calls"] = true };
            yield return new JsonObject { ["t"] = "notif_reset" };
        }

        private static string CallId(uint uid) => $"iphone-{uid}";
        private static string Key(uint uid) => $"i{uid}";

        /// <summary>The Notification Source characteristic changed.</summary>
        public List<Out> Source(byte[] b)
        {
            var o = new List<Out>();
            if (b.Length < 8) return o;
            uint uid = BitConverter.ToUInt32(b, 4);
            if (b[0] is 0 or 1)
            {
                if (!_items.TryGetValue(uid, out var item)) _items[uid] = item = new Item();
                item.Flags = b[1];
                item.Category = b[2];
                if (!_waiting.Contains(new Ask(uid, null))) _waiting.AddLast(new Ask(uid, null));
                Next(o);
            }
            else if (b[0] == 2)
            {
                _waiting.Remove(new Ask(uid, null));
                if (!_items.Remove(uid, out var i) || !i.Shown) return o;
                o.Add(new Out(null, i.Category is IncomingCall or ActiveCall
                    ? new JsonObject { ["t"] = "call_state", ["id"] = CallId(uid), ["state"] = "ended", ["muted"] = false, ["speaker"] = false, ["can"] = new JsonArray() }
                    : new JsonObject { ["t"] = "notif_remove", ["key"] = Key(uid) }));
            }
            return o;
        }

        /// <summary>One question at a time: the answers carry no marker of their own end.</summary>
        private void Next(List<Out> o)
        {
            if (_asked != null || _waiting.First is not { } n) return;
            _waiting.RemoveFirst();
            _buf.Clear();
            _asked = n.Value;
            var w = new List<byte>();
            if (n.Value.App is string app)
            {
                w.Add(1);
                w.AddRange(Encoding.UTF8.GetBytes(app));
                w.Add(0);
                w.Add(0);
            }
            else
            {
                w.Add(0);
                w.AddRange(BitConverter.GetBytes(n.Value.Uid));
                w.Add(0);
                foreach (var (id, max) in new (byte, ushort)[] { (1, 200), (2, 200), (3, 2000) }) { w.Add(id); w.AddRange(BitConverter.GetBytes(max)); }
                w.AddRange(new byte[] { 5, 6, 7 });
            }
            o.Add(new Out(w.ToArray(), null));
        }

        /// <summary>The iPhone refused the last question (a notification that is already gone): go on with the next.</summary>
        public List<Out> Refused()
        {
            var o = new List<Out>();
            _asked = null;
            Next(o);
            return o;
        }

        /// <summary>The Data Source characteristic changed: another piece of the answer.</summary>
        public List<Out> Data(byte[] b, DateTimeOffset now)
        {
            var o = new List<Out>();
            if (_asked is not { } ask) { _buf.Clear(); return o; }
            _buf.AddRange(b);
            if (ask.App is string app)
            {
                if (Attributes(1 + Encoding.UTF8.GetByteCount(app) + 1, 1) is not { } a) return o;
                _apps[app] = a.GetValueOrDefault((byte)0) ?? "";
                foreach (var uid in _items.Where(x => !x.Value.Shown && x.Value.Attrs.GetValueOrDefault((byte)0) == app).Select(x => x.Key).ToList()) Show(uid, now, o);
            }
            else
            {
                if (Attributes(5, 7) is not { } a) return o;
                if (_buf[0] != 0 || BitConverter.ToUInt32(_buf.Skip(1).Take(4).ToArray()) != ask.Uid) return Refused();
                if (_items.TryGetValue(ask.Uid, out var i))
                {
                    i.Attrs = a;
                    string id = i.Attrs.GetValueOrDefault((byte)0) ?? "";
                    if (id.Length == 0 || _apps.ContainsKey(id)) Show(ask.Uid, now, o);
                    else if (!_waiting.Contains(new Ask(0, id))) _waiting.AddFirst(new Ask(0, id));
                }
            }
            _asked = null;
            Next(o);
            return o;
        }

        /// <summary><paramref name="n"/> attributes of (id, u16 length, text); null while the answer is incomplete.</summary>
        private Dictionary<byte, string>? Attributes(int at, int n)
        {
            var d = new Dictionary<byte, string>();
            for (; n > 0; n--)
            {
                if (_buf.Count < at + 3) return null;
                int len = _buf[at + 1] | _buf[at + 2] << 8;
                if (_buf.Count < at + 3 + len) return null;
                d[_buf[at]] = Encoding.UTF8.GetString(_buf.GetRange(at + 3, len).ToArray());
                at += 3 + len;
            }
            return d;
        }

        private void Show(uint uid, DateTimeOffset now, List<Out> o)
        {
            var i = _items[uid];
            bool first = !i.Shown;
            string app = i[0], title = i[1], sub = i[2], text = i[3];
            // AirBridge's own banners on the iPhone came from this or another computer: never back again.
            if (app.StartsWith("com.shazan.airbridge", StringComparison.OrdinalIgnoreCase)) return;
            JsonObject m;
            if (i.Category is IncomingCall or ActiveCall)
            {
                bool ringing = i.Category == IncomingCall;
                var can = new JsonArray();
                if (ringing && (i.Flags & Positive) != 0) can.Add("answer");
                if ((i.Flags & Negative) != 0) can.Add(ringing ? "decline" : "end");
                m = new JsonObject { ["t"] = "call_state", ["id"] = CallId(uid), ["state"] = ringing ? "ringing" : "active", ["name"] = title, ["muted"] = false, ["speaker"] = false, ["can"] = can };
                if (!ringing) m["since"] = now.ToUnixTimeMilliseconds();
            }
            else
            {
                string name = _apps.GetValueOrDefault(app) is { Length: > 0 } n ? n : app.Split('.').Last();
                string body = sub.Length == 0 ? text : text.Length == 0 ? sub : sub + "\n" + text;
                long ts = DateTime.TryParseExact(i[5], "yyyyMMdd'T'HHmmss", null, System.Globalization.DateTimeStyles.AssumeLocal, out var when)
                    ? new DateTimeOffset(when).ToUnixTimeMilliseconds() : now.ToUnixTimeMilliseconds();
                m = new JsonObject
                {
                    ["t"] = "notif_post", ["key"] = Key(uid), ["pkg"] = app, ["app"] = name, ["title"] = title, ["text"] = body, ["ts"] = ts,
                    ["cat"] = i.Category switch { 4 => "social", 5 => "event", 6 => "email", 2 or 3 => "call", _ => "other" },
                    ["reply"] = false, ["alert"] = first && (i.Flags & (Silent | PreExisting)) == 0,
                };
                if ((i.Flags & Positive) != 0 && i[6].Length > 0) m["acts"] = new JsonArray(new JsonObject { ["i"] = 0, ["label"] = i[6] });
            }
            i.Shown = true;
            o.Add(new Out(null, m));
        }

        /// <summary>A command this PC's user gave (13.2, 13.3), as what to write to the iPhone and what to answer.</summary>
        public List<Out> Command(JsonObject m)
        {
            var o = new List<Out>();
            string S(string k) => m[k] is JsonValue v && v.TryGetValue(out string? s) ? s : "";
            uint? Uid(string prefix, string v) => v.StartsWith(prefix, StringComparison.Ordinal) && uint.TryParse(v[prefix.Length..], out var u) && _items.ContainsKey(u) ? u : null;
            void Press(uint uid, bool positive) => o.Add(new Out(new byte[] { 2 }.Concat(BitConverter.GetBytes(uid)).Append((byte)(positive ? 0 : 1)).ToArray(), null));
            void Failed(string why) => o.Add(new Out(null, new JsonObject { ["t"] = "call_result", ["id"] = S("id"), ["op"] = S("op"), ["ok"] = false, ["reason"] = why }));
            switch (S("t"))
            {
                case "call_action":
                    if (Uid("iphone-", S("id")) is not uint c) Failed("no_call");
                    else if (S("op") == "answer") Press(c, true);
                    else if (S("op") is "decline" or "end") Press(c, false);
                    else Failed("failed");
                    break;
                case "notif_dismiss":
                    if (Uid("i", S("key")) is uint d && (_items[d].Flags & Negative) != 0) Press(d, false);
                    break;
                case "notif_action":
                    if (Uid("i", S("key")) is uint a) Press(a, true);
                    break;
            }
            return o;
        }
    }
}
