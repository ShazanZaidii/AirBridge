using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json.Nodes;

namespace AirBridge.Net
{
    /// <summary>
    /// Every device's screen time as this PC shows it (§15, as <c>screentime_sink</c>), kept in
    /// %LOCALAPPDATA%\AirBridge\screentime-devices.json and app icons in ScreenTimeIcons. Messages arrive on any thread;
    /// <see cref="Changed"/> is raised on that thread (the page marshals to the UI). Nothing is relayed anywhere.
    /// </summary>
    public static class ScreenTimeShown
    {
        private static readonly object Gate = new();
        private static readonly string FilePath = Path.Combine(Log.Dir, "screentime-devices.json");
        public static string IconDir { get; } = Path.Combine(Log.Dir, "ScreenTimeIcons");
        private static ScreenTimeBoard? _board;
        private static DateTime _lastSave = DateTime.MinValue;

        public static event Action? Changed;

        /// <summary>The id this PC's own numbers are kept under (never a peer's id, which is a GUID).</summary>
        public const string OwnId = "this-pc";

        private static ScreenTimeBoard Board
        {
            get
            {
                if (_board != null) return _board;
                try { _board = ScreenTimeBoard.FromJson(File.Exists(FilePath) ? File.ReadAllText(FilePath) : null); }
                catch { _board = new ScreenTimeBoard(); }
                return _board;
            }
        }

        public static void OnMessage(PeerInfo peer, JsonObject o)
        {
            string? t = o["t"] is JsonValue v && v.TryGetValue(out string? s) ? s : null;
            if (t == "screen_time_icon") { SaveIcon(o); return; }
            if (t != "screen_time") return;
            bool ok;
            lock (Gate) ok = Board.Apply(peer.Id, peer.Name, peer.Platform, o, DateTime.UtcNow);
            if (!ok) { Log.Warn($"screen time from {peer.Name} did not parse"); return; }
            Save(force: false);
            Changed?.Invoke();
        }

        /// <summary>This PC's own numbers, shown alongside (never sent anywhere from here).</summary>
        public static void SetOwn(JsonObject? msg)
        {
            if (msg == null) return;
            lock (Gate) Board.Apply(OwnId, Words.T("This PC"), "windows", msg, DateTime.UtcNow);
        }

        public static void Forget(string id)
        {
            lock (Gate) { if (!Board.Devices.ContainsKey(id)) return; Board.Forget(id); }
            Save(force: true);
            Changed?.Invoke();
        }

        /// <summary>A copy to draw from (UI thread).</summary>
        public static ScreenTimeBoard Snapshot()
        {
            lock (Gate) return ScreenTimeBoard.FromJson(Board.ToJson());
        }

        public static string IconPath(string id)
        {
            var safe = new string(id.Select(c => char.IsLetterOrDigit(c) || c == '.' || c == '_' ? c : '_').ToArray()).Trim('.');
            if (safe.Length == 0) safe = "app";
            if (safe.Length > 120) safe = safe[..120];
            return Path.Combine(IconDir, safe + ".png");
        }

        private static void SaveIcon(JsonObject o)
        {
            if (o["id"] is not JsonValue iv || !iv.TryGetValue(out string? id) || string.IsNullOrEmpty(id) || id.Length > 200) return;
            if (o["png"] is not JsonValue pv || !pv.TryGetValue(out string? b64) || b64 == null || b64.Length > 140_000) return;
            try
            {
                var png = Convert.FromBase64String(b64);
                if (png.Length == 0 || png.Length > ScreenTimeWire.MaxIconBytes) return;
                Directory.CreateDirectory(IconDir);
                File.WriteAllBytes(IconPath(id), png);
                Changed?.Invoke();
            }
            catch (Exception ex) { Log.Warn($"screen time icon {id}: {ex.Message}"); }
        }

        private static void Save(bool force)
        {
            string json;
            lock (Gate)
            {
                if (!force && DateTime.UtcNow - _lastSave < TimeSpan.FromSeconds(20)) return;
                _lastSave = DateTime.UtcNow;
                json = Board.ToJson();
            }
            try { Directory.CreateDirectory(Log.Dir); File.WriteAllText(FilePath, json); }
            catch (Exception ex) { Log.Warn($"Could not save screen time: {ex.Message}"); }
        }

        /// <summary>Someone is looking: ask every device that can answer for fresh numbers.</summary>
        public static void RequestFresh()
        {
            foreach (var p in PeerBus.Peers().Where(p => p.Caps.Contains(ScreenTimeWire.SourceCap)))
                PeerBus.Send(p.Id, ScreenTimeWire.Request());
        }
    }
}
