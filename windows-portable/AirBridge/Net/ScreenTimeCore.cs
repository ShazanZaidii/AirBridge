using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace AirBridge.Net
{
    /// <summary>
    /// This PC's screen time (docs/protocol.md 15): time per app, hour and day, and the <c>screen_time</c> message built from it.
    /// Pure (no Windows APIs, no clock of its own), so AirBridge.ScreenTimeTests checks it on any OS.
    /// </summary>
    public sealed class ScreenTimeAccumulator
    {
        public sealed class App { public string Name { get; set; } = ""; public double Seconds { get; set; } }
        public sealed class Day
        {
            public double Seconds { get; set; }
            public double[] Hours { get; set; } = new double[24];
            public Dictionary<string, App> Apps { get; set; } = new();
        }

        /// <summary>By local date, "yyyy-MM-dd".</summary>
        public Dictionary<string, Day> Days { get; set; } = new();

        /// <summary>The longest single stretch counted at once (a missed lock never counts a whole night).</summary>
        public static readonly TimeSpan MaxSegment = TimeSpan.FromHours(4);

        public static string DayKey(DateTime local) => local.ToString("yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture);

        /// <summary>Adds the local time from <paramref name="start"/> to <paramref name="end"/> in app <paramref name="id"/>, split at hour boundaries.</summary>
        public void Add(string id, string name, DateTime start, DateTime end)
        {
            if (string.IsNullOrEmpty(id) || end <= start) return;
            var stop = end - start > MaxSegment ? start + MaxSegment : end;
            var cur = start;
            while (cur < stop)
            {
                var hourEnd = new DateTime(cur.Year, cur.Month, cur.Day, cur.Hour, 0, 0, cur.Kind).AddHours(1);
                var pieceEnd = hourEnd < stop ? hourEnd : stop;
                double secs = (pieceEnd - cur).TotalSeconds;
                var key = DayKey(cur);
                if (!Days.TryGetValue(key, out var day)) Days[key] = day = new Day();
                day.Seconds += secs;
                day.Hours[cur.Hour] += secs;
                if (!day.Apps.TryGetValue(id, out var app)) day.Apps[id] = app = new App { Name = name };
                app.Seconds += secs;
                if (!string.IsNullOrEmpty(name)) app.Name = name;
                cur = pieceEnd;
            }
        }

        /// <summary>Keeps only the newest <paramref name="keep"/> days.</summary>
        public void Prune(int keep)
        {
            foreach (var k in Days.Keys.OrderBy(k => k, StringComparer.Ordinal).SkipLast(keep).ToList()) Days.Remove(k);
        }

        /// <summary>The <c>screen_time</c> message: the newest days, each up to today with its hours and top apps (for the Mac's
        /// Screen Time page, which steps back through days and weeks).</summary>
        public JsonObject Message(DateTime nowLocal, int maxDays = 14, int maxApps = 20)
        {
            string today = DayKey(nowLocal);
            var arr = new JsonArray();
            foreach (var key in Days.Keys.OrderBy(k => k, StringComparer.Ordinal).TakeLast(maxDays))
            {
                var d = Days[key];
                var o = new JsonObject { ["day"] = key, ["s"] = (long)Math.Round(d.Seconds) };
                if (string.CompareOrdinal(key, today) <= 0)
                {
                    var hours = new JsonArray();
                    foreach (var h in d.Hours) hours.Add((long)Math.Round(h));
                    o["hours"] = hours;
                    var apps = new JsonArray();
                    foreach (var (aid, a) in TopApps(d, maxApps)) apps.Add(new JsonObject { ["id"] = aid, ["name"] = a.Name, ["s"] = (long)Math.Round(a.Seconds) });
                    o["apps"] = apps;
                }
                arr.Add(o);
            }
            return new JsonObject { ["t"] = "screen_time", ["days"] = arr };
        }

        /// <summary>Today's most used apps (whose icons are worth sending).</summary>
        public List<string> TopAppIds(DateTime nowLocal, int n) =>
            Days.TryGetValue(DayKey(nowLocal), out var d) ? TopApps(d, n).Select(x => x.Id).ToList() : new List<string>();

        private static IEnumerable<(string Id, App App)> TopApps(Day d, int n) =>
            d.Apps.Where(x => Math.Round(x.Value.Seconds) > 0)
                  .OrderByDescending(x => Math.Round(x.Value.Seconds)).ThenBy(x => x.Key, StringComparer.Ordinal)
                  .Take(n).Select(x => (x.Key, x.Value));

        public string ToJson() => JsonSerializer.Serialize(this);

        public static ScreenTimeAccumulator FromJson(string? json)
        {
            if (string.IsNullOrWhiteSpace(json)) return new ScreenTimeAccumulator();
            try
            {
                var a = JsonSerializer.Deserialize<ScreenTimeAccumulator>(json) ?? new ScreenTimeAccumulator();
                foreach (var d in a.Days.Values) if (d.Hours == null || d.Hours.Length != 24) d.Hours = new double[24];
                return a;
            }
            catch { return new ScreenTimeAccumulator(); }
        }
    }

    /// <summary>
    /// Every device's screen time as this PC shows it (§15, this PC as <c>screentime_sink</c>): the last 30 days per device,
    /// a day replaced when its sender sends it again, every value clamped to what a day or an hour can hold. Pure.
    /// </summary>
    public sealed class ScreenTimeBoard
    {
        public sealed class AppUse
        {
            public string Id { get; set; } = "";
            public string Name { get; set; } = "";
            public long Seconds { get; set; }
            public int? Opens { get; set; }
            public int? Notifs { get; set; }
            public string? Cat { get; set; }
        }

        public sealed class DayUse
        {
            public string Day { get; set; } = "";
            public long Seconds { get; set; }
            public long[] Hours { get; set; } = new long[24];
            public bool HasHours { get; set; }
            public int? Unlocks { get; set; }
            public int? Notifs { get; set; }
            /// <summary>First use, seconds after local midnight.</summary>
            public long? First { get; set; }
            public List<AppUse> Apps { get; set; } = new();
        }

        public sealed class Device
        {
            public string Name { get; set; } = "";
            public string Platform { get; set; } = "";
            public DateTime UpdatedUtc { get; set; }
            /// <summary>By day, "yyyy-MM-dd".</summary>
            public Dictionary<string, DayUse> Days { get; set; } = new();
        }

        public const int KeepDays = 30;
        private static readonly HashSet<string> Cats = new() { "social", "entertainment", "games", "productivity", "creativity", "reading", "travel", "shopping", "health", "utilities", "other" };

        /// <summary>By device id.</summary>
        public Dictionary<string, Device> Devices { get; set; } = new();

        private static long? Num(JsonNode? n)
        {
            if (n is not JsonValue v || v.GetValueKind() != JsonValueKind.Number) return null;
            if (v.TryGetValue(out long l)) return l;
            if (v.TryGetValue(out int i)) return i; // built in code rather than parsed
            if (v.TryGetValue(out double d) && !double.IsNaN(d) && Math.Abs(d) < 9e15) return (long)d;
            return null;
        }

        private static string? Str(JsonNode? n) => n is JsonValue v && v.TryGetValue(out string? s) ? s : null;

        private static bool ValidDay(string? d) =>
            d != null && d.Length == 10 && DateTime.TryParseExact(d, "yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture, System.Globalization.DateTimeStyles.None, out _);

        /// <summary>A <c>screen_time</c> message from <paramref name="id"/>. False = it didn't parse (nothing changed).</summary>
        public bool Apply(string id, string name, string platform, JsonObject m, DateTime nowUtc)
        {
            if (Str(m["t"]) != "screen_time" || m["days"] is not JsonArray arr) return false;
            var days = new List<DayUse>();
            foreach (var n in arr.TakeLast(31))
            {
                if (n is not JsonObject o || !ValidDay(Str(o["day"])) || Num(o["s"]) is not long secs) return false;
                var d = new DayUse { Day = Str(o["day"])!, Seconds = Math.Clamp(secs, 0, 86_400) };
                if (o["hours"] is JsonArray h && h.Count == 24)
                {
                    for (int i = 0; i < 24; i++) d.Hours[i] = Math.Clamp(Num(h[i]) ?? 0, 0, 3600);
                    d.HasHours = true;
                }
                if (Num(o["unlocks"]) is long u) d.Unlocks = (int)Math.Clamp(u, 0, 100_000);
                if (Num(o["notifs"]) is long nf) d.Notifs = (int)Math.Clamp(nf, 0, 1_000_000);
                if (Num(o["first"]) is long f) d.First = Math.Clamp(f, 0, 86_399);
                if (o["apps"] is JsonArray apps)
                    foreach (var an in apps.Take(50))
                    {
                        if (an is not JsonObject a || Str(a["id"]) is not string aid || aid.Length == 0 || aid.Length > 200) continue;
                        string? cat = Str(a["cat"]);
                        d.Apps.Add(new AppUse
                        {
                            Id = aid, Name = (Str(a["name"]) is string nm && nm.Trim().Length > 0 ? nm.Trim() : aid) is var x && x.Length > 80 ? x[..80] : x,
                            Seconds = Math.Clamp(Num(a["s"]) ?? 0, 0, 86_400),
                            Opens = Num(a["opens"]) is long op ? (int)Math.Clamp(op, 0, 100_000) : null,
                            Notifs = Num(a["notifs"]) is long an2 ? (int)Math.Clamp(an2, 0, 1_000_000) : null,
                            Cat = cat != null && Cats.Contains(cat) ? cat : null,
                        });
                    }
                days.Add(d);
            }
            if (!Devices.TryGetValue(id, out var dev)) Devices[id] = dev = new Device();
            if (name.Length > 0) dev.Name = name;
            if (platform.Length > 0) dev.Platform = platform;
            dev.UpdatedUtc = nowUtc;
            foreach (var d in days) dev.Days[d.Day] = d;
            foreach (var k in dev.Days.Keys.OrderBy(k => k, StringComparer.Ordinal).SkipLast(KeepDays).ToList()) dev.Days.Remove(k);
            return true;
        }

        public void Forget(string id) => Devices.Remove(id);

        /// <summary>One day: the total, the 24 hours and the apps, summed over <paramref name="ids"/> (null = every device).</summary>
        public DayUse Day(string day, IEnumerable<string>? ids = null)
        {
            var sum = new DayUse { Day = day };
            var apps = new Dictionary<string, AppUse>();
            foreach (var (id, dev) in Devices)
            {
                if (ids != null && !ids.Contains(id)) continue;
                if (!dev.Days.TryGetValue(day, out var d)) continue;
                sum.Seconds = Math.Min(86_400 * Math.Max(1, Devices.Count), sum.Seconds + d.Seconds);
                if (d.HasHours) { sum.HasHours = true; for (int i = 0; i < 24; i++) sum.Hours[i] += d.Hours[i]; }
                if (d.Unlocks is int u) sum.Unlocks = (sum.Unlocks ?? 0) + u;
                if (d.Notifs is int n) sum.Notifs = (sum.Notifs ?? 0) + n;
                foreach (var a in d.Apps)
                {
                    if (!apps.TryGetValue(a.Id, out var have)) apps[a.Id] = have = new AppUse { Id = a.Id, Name = a.Name, Cat = a.Cat };
                    have.Seconds += a.Seconds;
                    if (a.Opens is int o) have.Opens = (have.Opens ?? 0) + o;
                    if (a.Notifs is int an) have.Notifs = (have.Notifs ?? 0) + an;
                }
            }
            sum.Apps = apps.Values.OrderByDescending(a => a.Seconds).ThenBy(a => a.Id, StringComparer.Ordinal).ToList();
            return sum;
        }

        /// <summary>Totals of the 7 days ending on <paramref name="lastDay"/>, oldest first.</summary>
        public List<(string Day, long Seconds)> Week(DateTime lastDay, IEnumerable<string>? ids = null)
        {
            var list = new List<(string, long)>();
            for (int i = 6; i >= 0; i--)
            {
                string key = ScreenTimeAccumulator.DayKey(lastDay.AddDays(-i));
                list.Add((key, Day(key, ids).Seconds));
            }
            return list;
        }

        public string ToJson() => JsonSerializer.Serialize(this);

        public static ScreenTimeBoard FromJson(string? json)
        {
            if (string.IsNullOrWhiteSpace(json)) return new ScreenTimeBoard();
            try
            {
                var b = JsonSerializer.Deserialize<ScreenTimeBoard>(json) ?? new ScreenTimeBoard();
                foreach (var d in b.Devices.Values.SelectMany(x => x.Days.Values)) if (d.Hours == null || d.Hours.Length != 24) d.Hours = new long[24];
                return b;
            }
            catch { return new ScreenTimeBoard(); }
        }
    }

    /// <summary>"3 h 12 min", "45 min", "under a minute".</summary>
    public static class ScreenTimeText
    {
        public static string Duration(long secs)
        {
            if (secs < 60) return secs <= 0 ? Words.T("{0} min", 0) : Words.T("under a minute");
            long m = secs / 60;
            if (m < 60) return Words.T("{0} min", m);
            return m % 60 == 0 ? Words.T("{0} h", m / 60) : Words.T("{0} h {1} min", m / 60, m % 60);
        }
    }

    public static class ScreenTimeWire
    {
        /// <summary>The cap of a peer that answers <c>screen_time_request</c> at once.</summary>
        public const string SourceCap = "screentime_source";
        public static JsonObject Request() => new() { ["t"] = "screen_time_request" };

        /// <summary>The cap of a peer that shows screen time (the Mac's AirBridge widget).</summary>
        public const string Cap = "screentime_sink";
        public const int MaxIconBytes = 96 * 1024;

        public static JsonObject? IconMessage(string id, byte[] png) =>
            png.Length == 0 || png.Length > MaxIconBytes ? null : new JsonObject { ["t"] = "screen_time_icon", ["id"] = id, ["png"] = Convert.ToBase64String(png) };

        /// <summary>The app id for an executable path: the file name in lower case ("chrome.exe").</summary>
        public static string AppId(string exePathOrName) => exePathOrName.Trim().Split('\\', '/').Last().ToLowerInvariant();

        /// <summary>Windows parts that are not "using an app": the lock screen, sign-in, the screen saver.</summary>
        public static readonly HashSet<string> Ignored = new(StringComparer.OrdinalIgnoreCase)
            { "lockapp.exe", "logonui.exe", "scrnsave.scr", "consent.exe" };
    }
}
