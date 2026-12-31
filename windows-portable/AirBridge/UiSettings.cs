using System.Collections.Generic;
using System;
using System.IO;
using System.Text.Json;
using AirBridge.Net;

namespace AirBridge
{
    /// <summary>Look-and-feel settings, in %LOCALAPPDATA%\AirBridge\ui.json.</summary>
    public static class UiSettings
    {
        private sealed class Stored
        {
            public bool Glass { get; set; } = true;
            /// <summary>Space in Explorer shows the selected file (Preview/QuickPreview.cs).</summary>
            public bool SpacePreview { get; set; } = true;
            /// <summary>Tips and shortcuts have opened by themselves once (GuideWindow).</summary>
            public bool GuideSeen { get; set; }
            public bool GuideDecided { get; set; }
            public bool UpdateCheck { get; set; } = true;
            public string Language { get; set; } = "";
            /// <summary>The first-run setup (SetupWindow) has been shown once.</summary>
            public bool SetupShown { get; set; }
            /// <summary>Full screen on another computer's screen takes the whole keyboard (Windows key, Alt+Tab).</summary>
            public bool CaptureKeyboard { get; set; } = true;
            /// <summary>Shortcuts keep this PC's meaning there (Ctrl+C is ⌘C on a Mac); off: keys as printed.</summary>
            public bool ShortcutsLikeThisPc { get; set; } = true;
            /// <summary>The keyboard guide has been shown for these systems ("macos", "linux").</summary>
            public List<string> KeyGuides { get; set; } = new();
            /// <summary>Paired devices that said they are a TV (hello / mDNS "form" = "tv", protocol §3.1, #52), by id.</summary>
            public List<string> TvPeers { get; set; } = new();
            /// <summary>A shown screen's resolution ("auto", "1080p", "720p", "480p") and pictures a second (0 = Auto), see MirrorQuality.</summary>
            public string MirrorResolution { get; set; } = "auto";
            public int MirrorFps { get; set; }
            /// <summary>Offer Windows Hello automatically when the cursor crosses onto a locked phone (§16).</summary>
            public bool UnlockOnCross { get; set; } = true;
            /// <summary>Automatically forget paired devices that haven't connected for 30 days.</summary>
            public bool ForgetInactiveAfter30Days { get; set; }
        }

        /// <summary>The resolution or frame rate of shown screens changed (open mirror windows ask again).</summary>
        public static event Action? MirrorQualityChanged;

        public static string MirrorResolution
        {
            get { lock (Gate) return Input.MirrorQuality.Resolution(Load().MirrorResolution); }
            set { lock (Gate) { Load().MirrorResolution = value; Save(); } MirrorQualityChanged?.Invoke(); }
        }

        public static int MirrorFps
        {
            get { lock (Gate) return Input.MirrorQuality.Rate(Load().MirrorFps); }
            set { lock (Gate) { Load().MirrorFps = value; Save(); } MirrorQualityChanged?.Invoke(); }
        }

        /// <summary>The keyboard settings changed (open cast windows follow).</summary>
        public static event Action? KeyboardChanged;

        public static bool CaptureKeyboard
        {
            get { lock (Gate) return Load().CaptureKeyboard; }
            set { lock (Gate) { Load().CaptureKeyboard = value; Save(); } KeyboardChanged?.Invoke(); }
        }

        public static bool ShortcutsLikeThisPc
        {
            get { lock (Gate) return Load().ShortcutsLikeThisPc; }
            set { lock (Gate) { Load().ShortcutsLikeThisPc = value; Save(); } KeyboardChanged?.Invoke(); }
        }

        public static bool KeyGuideShown(string platform) { lock (Gate) return Load().KeyGuides.Contains(platform); }
        public static void SetKeyGuideShown(string platform)
        {
            lock (Gate) { var g = Load().KeyGuides; if (!g.Contains(platform)) { g.Add(platform); Save(); } }
        }

        /// <summary>A device said whether it is a TV (#52): remembered by id, so it shows as one while offline too. Its plat stays
        /// "android", so nothing else treats it differently.</summary>
        public static void NoteForm(string id, string? form)
        {
            if (string.IsNullOrEmpty(id)) return;
            bool tv = form == "tv";
            lock (Gate)
            {
                var l = Load().TvPeers ??= new();
                if (l.Contains(id) == tv) return;
                if (tv) l.Add(id); else l.Remove(id);
                Save();
            }
        }

        public static bool IsTv(string? id) { if (string.IsNullOrEmpty(id)) return false; lock (Gate) return Load().TvPeers?.Contains(id) == true; }

        private static readonly string FilePath = Path.Combine(Log.Dir, "ui.json");
        private static readonly object Gate = new();
        private static Stored? _s;

        /// <summary>Frosted-glass window backgrounds where Windows supports them (Windows 11). Off: plain dark windows.</summary>
        public static bool Glass
        {
            get { lock (Gate) return Load().Glass; }
            set { lock (Gate) { Load().Glass = value; Save(); } }
        }

        /// <summary>The chosen language (Words.Choices), "" = as Windows is set.</summary>
        public static string Language
        {
            get { lock (Gate) return Load().Language ?? ""; }
            set { lock (Gate) { Load().Language = value; Save(); } }
        }

        /// <summary>Look for a new version at the start (Update/Updater.cs).</summary>
        public static bool UpdateCheck
        {
            get { lock (Gate) return Load().UpdateCheck; }
            set { lock (Gate) { Load().UpdateCheck = value; Save(); } }
        }

        /// <summary>Once, at the first start of a version that opens the tips by itself: whoever had devices paired before doesn't
        /// need them, and an update is no reason to explain it again.</summary>
        public static void DecideGuide(bool usedBefore)
        {
            lock (Gate)
            {
                if (Load().GuideDecided) return;
                Load().GuideDecided = true;
                if (usedBefore) Load().GuideSeen = true;
                Save();
            }
        }

        public static bool GuideSeen
        {
            get { lock (Gate) return Load().GuideSeen; }
            set { lock (Gate) { Load().GuideSeen = value; Save(); } }
        }

        public static bool SpacePreview
        {
            get { lock (Gate) return Load().SpacePreview; }
            set { lock (Gate) { Load().SpacePreview = value; Save(); } }
        }

        public static bool SetupShown
        {
            get { lock (Gate) return Load().SetupShown; }
            set { lock (Gate) { Load().SetupShown = value; Save(); } }
        }

        /// <summary>Offer Windows Hello automatically when crossing onto a locked phone (§16). Default true.</summary>
        public static bool UnlockOnCross
        {
            get { lock (Gate) return Load().UnlockOnCross; }
            set { lock (Gate) { Load().UnlockOnCross = value; Save(); } }
        }

        /// <summary>Raised when <see cref="ForgetInactiveAfter30Days"/> changes.</summary>
        public static event Action? ForgetInactiveChanged;

        /// <summary>Automatically forget paired devices after 30 days without a connection. Default false.</summary>
        public static bool ForgetInactiveAfter30Days
        {
            get { lock (Gate) return Load().ForgetInactiveAfter30Days; }
            set { lock (Gate) { Load().ForgetInactiveAfter30Days = value; Save(); } ForgetInactiveChanged?.Invoke(); }
        }

        private static Stored Load()
        {
            if (_s != null) return _s;
            try { _s = File.Exists(FilePath) ? JsonSerializer.Deserialize<Stored>(File.ReadAllText(FilePath)) : null; }
            catch (Exception ex) { Log.Warn($"ui.json unreadable ({ex.Message}); using defaults"); }
            return _s ??= new Stored();
        }

        private static void Save()
        {
            try { Directory.CreateDirectory(Log.Dir); File.WriteAllText(FilePath, JsonSerializer.Serialize(_s)); }
            catch (Exception ex) { Log.Warn($"Could not save ui.json: {ex.Message}"); }
        }
    }
}
