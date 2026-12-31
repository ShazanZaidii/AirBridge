using System;

namespace AirBridge.Input
{
    /// <summary>
    /// How sharp and how smooth a shown screen is (docs/protocol.md 8.7 mirror_start), chosen in the mirror window's picture
    /// menu, the same choice for every window. Auto: as sharp as the window shows it, as smooth as this PC's display (up to 120
    /// a second). A lower choice helps a slow Wi-Fi. Pure, so it is checked by AirBridge.InputTests on any OS.
    /// </summary>
    public static class MirrorQuality
    {
        public static readonly string[] Resolutions = { "auto", "1080p", "720p", "480p" };
        /// <summary>The standard rates to choose from; 0 is Auto.</summary>
        public static readonly int[] Rates = { 0, 120, 60, 30 };

        public static string Resolution(string? r) => Array.IndexOf(Resolutions, r) >= 0 ? r! : "auto";
        public static int Rate(int r) => Array.IndexOf(Rates, r) >= 0 ? r : 0;

        /// <summary>The long and short side a resolution may have at most; null for Auto.</summary>
        public static (int Long, int Short)? Box(string r) => r switch
        {
            "1080p" => (1920, 1080),
            "720p" => (1280, 720),
            "480p" => (854, 480),
            _ => null,
        };

        /// <summary><paramref name="w"/>×<paramref name="h"/> (the window's pixels) made no larger than the resolution, keeping its shape.</summary>
        public static (int W, int H) Fit(int w, int h, string resolution)
        {
            if (Box(resolution) is not { } box || w <= 0 || h <= 0) return (w, h);
            double k = Math.Min(1, Math.Min((double)box.Long / Math.Max(w, h), (double)box.Short / Math.Min(w, h)));
            return ((int)(w * k) & ~1, (int)(h * k) & ~1);
        }

        /// <summary>Pictures a second to ask for: the chosen rate, or Auto's, the display's own (60, or 120 on a faster one).</summary>
        public static int Fps(int chosen, int displayHz) => chosen > 0 ? chosen : Math.Clamp(displayHz > 1 ? displayHz : 60, 30, 120);

        /// <summary>The bitrate to allow: 30 Mbit/s for a 1080p-sized picture at 60 a second, more for smoother, less for smaller.</summary>
        public static int Bitrate(int w, int h, int fps)
        {
            double pixels = Math.Min(1, (double)w * h / (1920 * 1080));
            return (int)Math.Clamp(30_000_000 * pixels * fps / 60, 4_000_000, 60_000_000);
        }

        /// <summary>The longest side Pro mirroring may send (scrcpy max_size).</summary>
        public static int ProMaxSize(string resolution) => Box(resolution)?.Long ?? 1920;
    }
}
