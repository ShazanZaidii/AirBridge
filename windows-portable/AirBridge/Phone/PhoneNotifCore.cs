using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace AirBridge.Phone
{
    // Phone notifications and calls on this PC (protocol.md §13): message parsing and the list / call state,
    // with no WPF or WinRT so AirBridge.PhoneTests can check it on any OS.

    public static class PhoneCaps
    {
        public const string NotifSource = "notif_source";
        public const string NotifSink = "notif_sink";
        public const string CallSource = "call_source";
        public const string CallSink = "call_sink";
        /// <summary>§13.5: presence, beacon and ring decisions.</summary>
        public const string CallRing = "call_ring";
        /// <summary>§13.5 One computer rings: this PC claims, the phone picks one across all computers.</summary>
        public const string RingPick = "call_ring_pick";
    }

    /// <summary>One message of a conversation. <see cref="From"/> null = the phone's user.</summary>
    public sealed record PhoneMsg(string? From, string Text, DateTimeOffset Ts);

    public sealed record PhoneAction(int Index, string Label);

    public sealed record PhoneNotif(
        string PhoneId, string Key, string Pkg, string App, string Title, string Text, string Sub, DateTimeOffset Ts,
        string Cat, string? Conv, IReadOnlyList<PhoneMsg> Msgs, bool CanReply, string? ReplyLabel,
        IReadOnlyList<PhoneAction> Actions, bool Alert)
    {
        /// <summary>§13.2 <c>kind</c>: null = an ordinary notification; "ongoing" (VPN, USB, music: can't be cleared) or
        /// "silent" = a status entry, listed under Silent and never a toast.</summary>
        public string? Kind { get; init; }
        public bool IsStatus => Kind != null;
        /// <summary>Android lets no app clear an ongoing notification.</summary>
        public bool CanClear => Kind != "ongoing";
        public string Id => MakeId(PhoneId, Key);
        public static string MakeId(string phone, string key) => phone + "|" + key;
        public string Headline => Title.Length == 0 ? App : Title;
        public string Body => Text.Length == 0 ? (Msgs.Count > 0 ? Msgs[^1].Text : "") : Text;
    }

    public enum PhoneCallState { Ringing, Active, Held, Ended }

    /// <summary>One place the phone can play a call (§13.5 <c>routes</c>). <see cref="Computer"/> = a computer's own
    /// hands-free link, not offered as a phone route.</summary>
    public sealed record PhoneRoute(string Id, string Kind, string? Name, bool Computer);

    /// <summary>How the Audio menu names and draws a phone route.</summary>
    public static class RouteText
    {
        /// <summary>The earpiece is the phone itself ("V2404"), the speaker "Speaker", headsets by their name.</summary>
        public static string Name(PhoneRoute r, string phoneName) => r.Kind switch
        {
            "earpiece" => phoneName,
            "speaker" => Words.T("Speaker"),
            "wired" => r.Name ?? Words.T("Headphones"),
            "usb" => r.Name ?? Words.T("USB Headset"),
            "hearing_aid" => r.Name ?? Words.T("Hearing Aid"),
            _ => r.Name ?? Words.T("Bluetooth Headset"),
        };

        /// <summary>A Segoe MDL2 / Fluent glyph for the route.</summary>
        public static string Glyph(PhoneRoute r)
        {
            string n = (r.Name ?? "").ToLowerInvariant();
            return r.Kind switch
            {
                "earpiece" => "\uE8EA", // cell phone
                "speaker" => "\uE767",  // volume
                _ when n.Contains("car") || n.Contains("auto") => "\uE804",
                _ => "\uE7F6",          // headphones
            };
        }

        /// <summary>The phone routes for the menu: a computer's own hands-free link left out.</summary>
        public static IReadOnlyList<PhoneRoute> MenuRoutes(IEnumerable<PhoneRoute> routes) => routes.Where(r => !r.Computer).ToList();
    }

    public sealed record PhoneCall(
        string PhoneId, string Id, PhoneCallState State, string? Name, string? Number, DateTimeOffset? Since,
        bool Muted, bool Speaker, IReadOnlyCollection<string> Can)
    {
        /// <summary>The number's label in the phone's contacts ("Mobile"), §13.5.</summary>
        public string? Label { get; init; }
        /// <summary>Where the phone can play the call and the one in use (§13.5), empty from older phones.</summary>
        public IReadOnlyList<PhoneRoute> Routes { get; init; } = Array.Empty<PhoneRoute>();
        public string? Route { get; init; }

        public string Caller => CallerText.Title(Name, Number);

        public bool Same(PhoneCall o) => o.Id == Id && o.State == State && o.Name == Name && o.Number == Number && o.Label == Label
                                         && o.Since == Since && o.Muted == Muted && o.Speaker == Speaker
                                         && o.Route == Route && o.Routes.SequenceEqual(Routes)
                                         && o.Can.OrderBy(x => x).SequenceEqual(Can.OrderBy(x => x));
    }

    public sealed record PhoneRelayState(bool Notifs, bool Calls, string? Why);

    public static class PhoneWire
    {
        public const int MaxKey = 64;

        private static string? S(JsonObject o, string k) =>
            o[k] is JsonValue v && v.TryGetValue(out string? s) ? s : null;

        private static bool? B(JsonObject o, string k) =>
            o[k] is JsonValue v && v.GetValueKind() is JsonValueKind.True or JsonValueKind.False ? v.GetValue<bool>() : null;

        private static long? L(JsonObject o, string k)
        {
            if (o[k] is not JsonValue v || v.GetValueKind() != JsonValueKind.Number) return null;
            if (v.TryGetValue(out long l)) return l;
            if (v.TryGetValue(out double d) && !double.IsNaN(d) && Math.Abs(d) < 9e15) return (long)d;
            return null;
        }

        private static DateTimeOffset? At(long? ms)
        {
            if (ms is not long m) return null;
            try { return DateTimeOffset.FromUnixTimeMilliseconds(m); } catch (ArgumentOutOfRangeException) { return null; }
        }

        private static string Clip(string? s, int max)
        {
            string t = (s ?? "").Trim();
            return t.Length <= max ? t : t.Substring(0, max - 1).TrimEnd() + "…";
        }

        public static string? ValidKey(string? k) => string.IsNullOrEmpty(k) || k.Length > MaxKey ? null : k;

        public static PhoneNotif? ParsePost(JsonObject m, string phone)
        {
            if (S(m, "t") != "notif_post" || ValidKey(S(m, "key")) is not string key) return null;
            var msgs = new List<PhoneMsg>();
            if (m["msgs"] is JsonArray arr)
                foreach (var n in arr.Take(10))
                {
                    if (n is not JsonObject d || S(d, "text") is not string text || text.Length == 0) continue;
                    bool me = B(d, "me") == true;
                    msgs.Add(new PhoneMsg(me ? null : Clip(S(d, "from"), 80), Clip(text, 1000), At(L(d, "ts")) ?? DateTimeOffset.Now));
                }
            var acts = new List<PhoneAction>();
            if (m["acts"] is JsonArray aa)
                foreach (var n in aa.Take(3))
                {
                    if (n is not JsonObject d || S(d, "label") is not string label || label.Length == 0) continue;
                    if (L(d, "i") is not long i || i < 0 || i >= 16) continue;
                    acts.Add(new PhoneAction((int)i, Clip(label, 40)));
                }
            string pkg = Clip(S(m, "pkg"), 200);
            string app = Clip(S(m, "app"), 80);
            string? conv = S(m, "conv") is string c && Clip(c, 200).Length > 0 ? Clip(c, 200) : null;
            // Unknown kinds from a newer phone are still status entries: listing quietly is the safe reading.
            string? kind = S(m, "kind") is string k && k.Length > 0 ? (k is "ongoing" or "silent" ? k : "silent") : null;
            return new PhoneNotif(phone, key, pkg, app.Length == 0 ? pkg : app, Clip(S(m, "title"), 200), Clip(S(m, "text"), 2000),
                Clip(S(m, "sub"), 200), At(L(m, "ts")) ?? DateTimeOffset.Now, S(m, "cat") ?? "other", conv, msgs,
                B(m, "reply") == true, S(m, "reply_label") is string rl ? Clip(rl, 40) : null, acts, kind == null && (B(m, "alert") ?? true))
            { Kind = kind };
        }

        public static PhoneCall? ParseCall(JsonObject m, string phone)
        {
            if (S(m, "t") != "call_state" || ValidKey(S(m, "id")) is not string id) return null;
            PhoneCallState? st = S(m, "state") switch
            {
                "ringing" => PhoneCallState.Ringing, "active" => PhoneCallState.Active,
                "held" => PhoneCallState.Held, "ended" => PhoneCallState.Ended, _ => null,
            };
            if (st is null) return null;
            var can = new HashSet<string>();
            if (m["can"] is JsonArray ca)
                foreach (var n in ca) if (n is JsonValue v && v.TryGetValue(out string? s) && s != null) can.Add(s);
            return new PhoneCall(phone, id, st.Value, S(m, "name") is string nm ? Clip(nm, 100) : null,
                S(m, "number") is string nb ? Clip(nb, 40) : null, At(L(m, "since")), B(m, "muted") == true, B(m, "speaker") == true, can)
            {
                Label = S(m, "label") is string lb && Clip(lb, 40).Length > 0 ? Clip(lb, 40) : null,
                Routes = ParseRoutes(m["routes"]),
                Route = S(m, "route") is string rt && rt.Length <= 80 ? rt : null,
            };
        }

        public static IReadOnlyList<PhoneRoute> ParseRoutes(JsonNode? n)
        {
            var list = new List<PhoneRoute>();
            if (n is not JsonArray a) return list;
            foreach (var e in a.Take(12))
            {
                if (e is not JsonObject d || S(d, "id") is not string id || id.Length == 0 || id.Length > 80 || S(d, "kind") is not string kind || kind.Length == 0) continue;
                string? name = S(d, "name") is string nm && Clip(nm, 60).Length > 0 ? Clip(nm, 60) : null;
                list.Add(new PhoneRoute(id, kind, name, B(d, "computer") == true));
            }
            return list;
        }

        /// <summary>`call_photo` (§13.5): JPEG bytes of the caller's photo for call `id`.</summary>
        public static (string id, byte[] jpg)? ParseCallPhoto(JsonObject m)
        {
            if (S(m, "t") != "call_photo" || ValidKey(S(m, "id")) is not string id || S(m, "jpg") is not string b64 || b64.Length > 60_000) return null;
            try { var d = Convert.FromBase64String(b64); return d.Length == 0 ? null : (id, d); } catch (FormatException) { return null; }
        }

        /// <summary>`call_beacon` (§13.5): (true, key…) while the phone advertises, (true, null…) when it stopped; null = not this message / malformed.</summary>
        public static (bool ok, byte[]? key, string uuid, int period)? ParseBeacon(JsonObject m)
        {
            if (S(m, "t") != "call_beacon") return null;
            if (B(m, "on") != true) return (true, null, BeaconCrypto.ServiceUuid, 900);
            byte[] key;
            try { key = Convert.FromBase64String(S(m, "key") ?? ""); } catch (FormatException) { return null; }
            if (key.Length < 16 || key.Length > 64) return null;
            int period = (int)Math.Clamp(L(m, "period") ?? 900, 60, 86_400);
            return (true, key, S(m, "uuid") ?? BeaconCrypto.ServiceUuid, period);
        }

        /// <summary>§13.5: whether this PC would ring for call <paramref name="id"/>, how recently it was used, whether the phone is near.</summary>
        public static JsonObject RingClaim(string id, bool wants, long? inputMs, bool near)
        {
            var m = new JsonObject { ["t"] = "call_ring_claim", ["id"] = id, ["wants"] = wants, ["near"] = near };
            if (inputMs is long ms) m["input_ms"] = ms;
            return m;
        }

        /// <summary>`call_ring_pick`: (id, ring) or null.</summary>
        public static (string id, bool ring)? ParseRingPick(JsonObject m) =>
            S(m, "t") == "call_ring_pick" && ValidKey(S(m, "id")) is string id && B(m, "ring") is bool r ? (id, r) : null;

        public static JsonObject Ring(string id, bool silencePhone) => new() { ["t"] = "call_ring", ["id"] = id, ["phone"] = silencePhone ? "silent" : "ring" };

        public static PhoneRelayState? ParseState(JsonObject m) =>
            S(m, "t") == "notif_state" ? new PhoneRelayState(B(m, "notifs") == true, B(m, "calls") == true, S(m, "why")) : null;

        // Sink → source.
        public static JsonObject Sub(bool notifs, bool calls) => new() { ["t"] = "notif_sub", ["notifs"] = notifs, ["calls"] = calls };
        public static JsonObject Dismiss(string key) => new() { ["t"] = "notif_dismiss", ["key"] = key };
        public static JsonObject Reply(string key, string text) =>
            new() { ["t"] = "notif_reply", ["key"] = key, ["text"] = text.Length > 4000 ? text.Substring(0, 4000) : text };
        public static JsonObject Action(string key, int i) => new() { ["t"] = "notif_action", ["key"] = key, ["i"] = i };
        public static JsonObject Open(string key) => new() { ["t"] = "notif_open", ["key"] = key };
        public static JsonObject CallAction(string id, string op) => new() { ["t"] = "call_action", ["id"] = id, ["op"] = op };
        public static JsonObject CallRoute(string id, string dev) => new() { ["t"] = "call_action", ["id"] = id, ["op"] = "route", ["dev"] = dev };
    }

    /// <summary>The notifications shown on this PC, from every phone. Not thread-safe (UI thread).</summary>
    public sealed class PhoneNotifStore
    {
        private readonly Dictionary<string, PhoneNotif> _items = new();
        /// <summary>§13.1 <c>notif_order</c>: each notification's place in its phone's shade (0 = top), by id.</summary>
        private readonly Dictionary<string, int> _rank = new();
        /// <summary>Ids the phone shows under its Silent header.</summary>
        private readonly HashSet<string> _silent = new();
        /// <summary>Phones that sent an order (older ones don't: newest first, status entries as Silent).</summary>
        private readonly HashSet<string> _ordered = new();
        public int MaxPerPhone { get; init; } = 200;
        public IReadOnlyDictionary<string, PhoneNotif> Items => _items;
        public int Count => _items.Count;

        public abstract record Change
        {
            public sealed record None : Change;
            /// <summary>The phone's shade order or sections changed.</summary>
            public sealed record Reordered : Change;
            public sealed record Posted(PhoneNotif Notif, bool IsNew) : Change;
            public sealed record Removed(IReadOnlyList<string> Ids) : Change;
        }

        public Change Apply(JsonObject m, string phone)
        {
            switch (m["t"] is JsonValue tv && tv.TryGetValue(out string? t) ? t : null)
            {
                case "notif_post":
                    if (PhoneWire.ParsePost(m, phone) is not PhoneNotif n) return new Change.None();
                    bool isNew = !_items.ContainsKey(n.Id);
                    _items[n.Id] = n;
                    Trim(phone);
                    return new Change.Posted(n, isNew);
                case "notif_remove":
                    if (PhoneWire.ValidKey(m["key"] is JsonValue kv && kv.TryGetValue(out string? k) ? k : null) is not string key)
                        return new Change.None();
                    string id = PhoneNotif.MakeId(phone, key);
                    return _items.Remove(id) ? new Change.Removed(new[] { id }) : new Change.None();
                case "notif_order":
                {
                    var keys = (m["keys"] as JsonArray ?? new JsonArray()).Take(1000)
                        .Select(n => PhoneWire.ValidKey(n is JsonValue v && v.TryGetValue(out string? x) ? x : null)).OfType<string>().ToList();
                    var silent = (m["silent"] as JsonArray ?? new JsonArray())
                        .Select(n => PhoneWire.ValidKey(n is JsonValue v && v.TryGetValue(out string? x) ? x : null)).OfType<string>();
                    ForgetOrder(phone);
                    for (int i = 0; i < keys.Count; i++) _rank.TryAdd(PhoneNotif.MakeId(phone, keys[i]), i);
                    foreach (var sk in silent) _silent.Add(PhoneNotif.MakeId(phone, sk));
                    _ordered.Add(phone);
                    return new Change.Reordered();
                }
                case "notif_reset":
                    return RemoveAll(phone);
                case "notif_state":
                    return PhoneWire.ParseState(m) is { Notifs: false } ? RemoveAll(phone) : new Change.None();
                default:
                    return new Change.None();
            }
        }

        private void ForgetOrder(string phone)
        {
            string pre = phone + "|";
            foreach (var k in _rank.Keys.Where(k => k.StartsWith(pre, StringComparison.Ordinal)).ToList()) _rank.Remove(k);
            _silent.RemoveWhere(k => k.StartsWith(pre, StringComparison.Ordinal));
            _ordered.Remove(phone);
        }

        public Change RemoveAll(string phone)
        {
            ForgetOrder(phone);
            var ids = _items.Values.Where(n => n.PhoneId == phone).Select(n => n.Id).ToList();
            foreach (var id in ids) _items.Remove(id);
            return ids.Count == 0 ? new Change.None() : new Change.Removed(ids);
        }

        public bool Remove(string id) => _items.Remove(id);

        /// <summary>Puts back one taken out ahead of the phone (a clear the phone then refused).</summary>
        public void Restore(PhoneNotif n) => _items[n.Id] = n;

        private void Trim(string phone)
        {
            var mine = _items.Values.Where(n => n.PhoneId == phone).OrderBy(n => n.Ts).ToList();
            for (int i = 0; i < mine.Count - MaxPerPhone; i++) _items.Remove(mine[i].Id);
        }

        public sealed record Group(string PhoneId, string Pkg, string App, IReadOnlyList<PhoneNotif> Items)
        {
            public string Id => PhoneId + "|" + Pkg;
        }

        /// <summary>Under the phone's Silent header: where the phone puts it, or (a phone that sends no order) any status entry.</summary>
        public bool IsSilent(PhoneNotif n) => _ordered.Contains(n.PhoneId) ? _silent.Contains(n.Id) : n.IsStatus;

        /// <summary>The phone's shade order; ones it hasn't placed yet (just posted) on top, newest first.</summary>
        private int Compare(PhoneNotif a, PhoneNotif b)
        {
            bool ha = _rank.TryGetValue(a.Id, out int x), hb = _rank.TryGetValue(b.Id, out int y);
            if (ha && hb) return x != y ? x.CompareTo(y) : b.Ts.CompareTo(a.Ts);
            if (ha != hb) return ha ? 1 : -1;
            return b.Ts.CompareTo(a.Ts);
        }

        /// <summary>
        /// Grouped by device and app. <paramref name="silent"/> picks the main list (false) or the Silent section (true).
        /// One device (<paramref name="device"/>, or the only one there is): exactly its shade order, a group sitting where
        /// its first notification sits. All devices together: newest group first across them (their orders can't be
        /// merged), each group still in its device's order inside.
        /// </summary>
        public IReadOnlyList<Group> Groups(bool silent = false, string? device = null)
        {
            var list = _items.Values.Where(n => IsSilent(n) == silent && (device == null || n.PhoneId == device))
                .GroupBy(n => n.PhoneId + "|" + n.Pkg)
                .Select(g => { var l = g.ToList(); l.Sort(Compare); return new Group(l[0].PhoneId, l[0].Pkg, l[0].App, l); })
                .ToList();
            if (list.Select(g => g.PhoneId).Distinct().Count() <= 1)
            {
                list.Sort((a, b) => Compare(a.Items[0], b.Items[0]));
                return list;
            }
            static DateTimeOffset Latest(Group g) => g.Items.Max(n => n.Ts);
            return list.OrderByDescending(Latest).ThenBy(g => g.Id, StringComparer.Ordinal).ToList();
        }

        /// <summary>Devices with something listed here, in a stable order.</summary>
        public IReadOnlyList<string> Devices => _items.Values.Select(n => n.PhoneId).Distinct().OrderBy(x => x, StringComparer.Ordinal).ToList();

        /// <summary>Ordinary notifications only (status entries are not news).</summary>
        public int NewsCount => _items.Values.Count(n => !n.IsStatus);
    }

    /// <summary>
    /// "Don't show this again": this exact notification (this app, this title and text) never shows on this PC again.
    /// The phone isn't told and keeps showing it. Surrounding and repeated spaces and line breaks don't count.
    /// </summary>
    public sealed record PhoneNotifBlock(string Pkg, string App, string Title, string Text)
    {
        public static PhoneNotifBlock Of(PhoneNotif n) => new(n.Pkg, n.App, Normal(n.Title), Normal(n.Body));
        public bool Matches(PhoneNotif n) => n.Pkg == Pkg && Normal(n.Title) == Title && Normal(n.Body) == Text;
        public static string Normal(string s) => string.Join(" ", s.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        public static bool IsBlocked(PhoneNotif n, IEnumerable<PhoneNotifBlock> blocks) => blocks.Any(b => b.Matches(n));
    }

    /// <summary>
    /// Swiping a notification sideways to clear it, the way a phone's shade does: from a precision touchpad's two-finger
    /// sideways scroll (WM_MOUSEHWHEEL, which has no "fingers lifted" event, so a short pause ends it) or a mouse drag.
    /// Says how far the row should follow and, at the end, whether that was far enough.
    /// </summary>
    public sealed class SwipeTracker
    {
        public enum Outcome { None, Away, Back }

        /// <summary>How far (DIPs) a swipe has to go to clear.</summary>
        public const double Threshold = 70;
        /// <summary>A two-finger swipe ends this long after its last scroll event.</summary>
        public static readonly TimeSpan Pause = TimeSpan.FromMilliseconds(160);
        /// <summary>DIPs the row moves per WHEEL_DELTA (120) of sideways scroll.</summary>
        public const double PerNotch = 40;

        public string? Id { get; private set; }
        public double Dx { get; private set; }
        public DateTime Last { get; private set; }
        public bool Active => Id != null;

        /// <summary>Sideways scroll over row <paramref name="id"/>; + delta = scroll right (fingers moving left).</summary>
        public double Wheel(string id, int delta, DateTime now)
        {
            if (Id != id) { Id = id; Dx = 0; }
            Dx -= delta / 120.0 * PerNotch;
            Last = now;
            return Dx;
        }

        /// <summary>A mouse drag over row <paramref name="id"/>, <paramref name="dx"/> from where it started.</summary>
        public double Drag(string id, double dx, DateTime now)
        {
            Id = id; Dx = dx; Last = now;
            return Dx;
        }

        /// <summary>Called on a timer: a two-finger swipe that paused long enough is over.</summary>
        public Outcome Tick(DateTime now) => Active && now - Last >= Pause ? End() : Outcome.None;

        /// <summary>The fingers lifted / the mouse button came up.</summary>
        public Outcome End()
        {
            if (!Active) return Outcome.None;
            var o = Math.Abs(Dx) >= Threshold ? Outcome.Away : Outcome.Back;
            Id = null;
            return o;
        }

        /// <summary>A mouse drag counts as a swipe once it went this far, mostly sideways.</summary>
        public static bool IsSideways(double dx, double dy) => Math.Abs(dx) >= 6 && Math.Abs(dx) > Math.Abs(dy) * 1.2;
    }

    /// <summary>One call per phone; ended calls disappear. Not thread-safe (UI thread).</summary>
    public sealed class PhoneCallBoard
    {
        private readonly Dictionary<string, PhoneCall> _calls = new();
        public IReadOnlyDictionary<string, PhoneCall> Calls => _calls;

        public enum Kind { None, Shown, Updated, Ended }

        public (Kind kind, PhoneCall? call) Apply(JsonObject m, string phone)
        {
            if (PhoneWire.ParseCall(m, phone) is not PhoneCall c) return (Kind.None, null);
            _calls.TryGetValue(phone, out var old);
            if (c.State == PhoneCallState.Ended)
            {
                if (old == null || old.Id != c.Id) return (Kind.None, null);
                _calls.Remove(phone);
                return (Kind.Ended, c);
            }
            _calls[phone] = c;
            if (old != null && old.Id == c.Id) return old.Same(c) ? (Kind.None, null) : (Kind.Updated, c);
            return (Kind.Shown, c);
        }

        public PhoneCall? PhoneGone(string phone) => _calls.Remove(phone, out var c) ? c : null;
    }
}
