using System;
using System.Collections.Generic;
using System.Text.Json.Nodes;

namespace AirBridge.Input
{
    /// <summary>What the phone mirror window shows (docs/protocol.md §8.7, phone as source).</summary>
    public enum PhoneMirrorPhase { Connecting, WaitingForConsent, Streaming, Stopped }

    /// <summary>A display the other computer can show (§8.7 mirror_info "displays").</summary>
    public sealed record MirrorDisplayChoice(string Id, string Name, int W, int H);

    /// <summary>Snapshot of one phone mirror. Immutable; <see cref="PhoneMirrorReducer"/> produces the next one.</summary>
    public sealed record PhoneMirrorState
    {
        public PhoneMirrorPhase Phase { get; init; } = PhoneMirrorPhase.Connecting;
        public string? StopText { get; init; }
        public string Codec { get; init; } = "h264";
        /// <summary>Stream size (mirror_info w/h) and the phone screen in pixels (display), 0 until known.</summary>
        public int StreamW { get; init; }
        public int StreamH { get; init; }
        public int DisplayW { get; init; }
        public int DisplayH { get; init; }
        /// <summary>Phone screen corner radius in display pixels, 0 = unknown.</summary>
        public int Corner { get; init; }
        /// <summary>mirror_state: the phone takes input (Universal Control on), can type, is locked.</summary>
        public bool Control { get; init; }
        public bool Typing { get; init; }
        public bool Locked { get; init; }
        public bool HasPicture { get; init; }
        /// <summary>§8.7 <c>mirror_cursor</c>: the shape of a computer's own cursor right now, shown as this PC's pointer
        /// over the picture; null = none sent (phones), the round touch pointer.</summary>
        public string? CursorShape { get; init; }
        /// <summary>The displays to choose from, left to right; empty when there is only one or the source doesn't say.</summary>
        public IReadOnlyList<MirrorDisplayChoice> Displays { get; init; } = Array.Empty<MirrorDisplayChoice>();
        /// <summary>The one shown now.</summary>
        public string? DisplayId { get; init; }
    }

    /// <summary>
    /// Sizes of the mirror window's picture (DIPs, without the bar), like the Mac's: a phone opens at a Pixel 9 Pro's
    /// width, a computer at about two thirds of the screen, and maximise fills the screen at the picture's own shape.
    /// </summary>
    public static class MirrorWindowGeometry
    {
        /// <summary>A Pixel 9 Pro's screen width in DIPs.</summary>
        public const double PixelWidth = 412;

        /// <summary>A phone, upright: Pixel 9 Pro width, no taller than the work area allows (<paramref name="chrome"/> = bar + gap).</summary>
        public static (double w, double h) InitialPhone(double aspect, double areaW, double areaH, double chrome)
        {
            double portrait = Math.Min(aspect, 1 / aspect);
            double w = PixelWidth, h = w / portrait, maxH = areaH - chrome - 20;
            if (h > maxH) { h = maxH; w = h * portrait; }
            if (aspect > 1) (w, h) = (h, h / aspect); // already turned: same height as upright, landscape width
            if (w > areaW - 40) { w = areaW - 40; h = w / aspect; }
            return (Math.Round(w), Math.Round(h));
        }

        /// <summary>A computer's screen: about two thirds of this screen's width, its own proportions.</summary>
        public static (double w, double h) InitialComputer(double aspect, double areaW, double areaH, double chrome)
        {
            double w = Math.Min(1280, areaW * 0.66), h = w / aspect, maxH = areaH - chrome - 20;
            if (h > maxH) { h = maxH; w = h * aspect; }
            return (Math.Round(w), Math.Round(h));
        }

        /// <summary>Maximised: as big as the work area allows at the picture's shape, no room kept for the bar (it floats
        /// over the picture), centred. Returns left, top, width, height.</summary>
        public static (double x, double y, double w, double h) Maximized(double aspect, double areaX, double areaY, double areaW, double areaH)
        {
            double h = areaH, w = h * aspect;
            if (w > areaW) { w = areaW; h = w / aspect; }
            w = Math.Floor(w); h = Math.Floor(h);
            return (Math.Round(areaX + (areaW - w) / 2), Math.Round(areaY + (areaH - h) / 2), w, h);
        }
    }

    /// <summary>Pure message handling for the sink side of phone mirroring. Platform-free (AirBridge.InputTests).</summary>
    public static class PhoneMirrorReducer
    {
        /// <summary>A mirror message written for a phone ("The phone disconnected"), with <paramref name="device"/> (a computer's name) in its place.</summary>
        public static string Wording(string text, string device)
        {
            foreach (var (phone, computer) in new[]
            {
                ("Stopped on the phone", "Stopped on {0}"), ("Phone is locked", "{0} is locked"), ("The phone disconnected", "{0} disconnected"),
                ("Another computer is showing this phone", "Another computer is showing {0}"),
                ("Nobody allowed it on the phone", "Nobody allowed it on {0}"), ("Not allowed on the phone", "Not allowed on {0}"),
                ("The phone can't encode video for this PC", "{0} can't encode video for this PC"), ("The phone stopped sharing its screen", "{0} stopped sharing its screen"),
            })
                if (text == Words.T(phone)) return Words.T(computer, device);
            return text;
        }

        public static string StopText(string? reason) => reason switch
        {
            "user" => Words.T("Stopped on the phone"),
            "locked" => Words.T("Phone is locked"),
            "replaced" => Words.T("Another computer is showing this phone"),
            "no ack" => Words.T("The connection was too slow"),
            _ => Words.T("Stopped"),
        };

        public static string ErrorText(string? code, string? reason) => code switch
        {
            "mirror_permission" => reason == "timeout" ? Words.T("Nobody allowed it on the phone") : Words.T("Not allowed on the phone"),
            "mirror_codec" => Words.T("The phone can't encode video for this PC"),
            _ => Words.T("The phone stopped sharing its screen"),
        };

        private static IReadOnlyList<MirrorDisplayChoice> Choices(JsonArray? list)
        {
            var all = new List<MirrorDisplayChoice>();
            foreach (var n in list ?? new JsonArray())
                if (all.Count < 16 && n is JsonObject o && Msg.Str(o, "id") is { Length: > 0 and <= 128 } id)
                {
                    string name = Msg.Str(o, "name") ?? "";
                    all.Add(new MirrorDisplayChoice(id, name.Length > 64 ? name[..64] : name, (int)(Msg.Num(o, "w") ?? 0), (int)(Msg.Num(o, "h") ?? 0)));
                }
            return all.Count > 1 ? all : Array.Empty<MirrorDisplayChoice>();
        }

        /// <summary>Next state for a control message from the phone; returns the same instance when nothing changed.</summary>
        public static PhoneMirrorState Apply(PhoneMirrorState s, JsonObject m)
        {
            switch (Msg.Str(m, "t"))
            {
                case "mirror_wait":
                    return s.Phase == PhoneMirrorPhase.Stopped ? s : s with { Phase = PhoneMirrorPhase.WaitingForConsent };
                case "mirror_info":
                {
                    int w = (int)(Msg.Num(m, "w") ?? 0), h = (int)(Msg.Num(m, "h") ?? 0);
                    if (w <= 0 || h <= 0) return s;
                    var d = m["display"] as JsonObject;
                    return s with
                    {
                        Phase = PhoneMirrorPhase.Streaming,
                        Codec = Msg.Str(m, "codec") ?? "h264",
                        StreamW = w, StreamH = h,
                        DisplayW = d != null ? (int)(Msg.Num(d, "w") ?? w) : w,
                        DisplayH = d != null ? (int)(Msg.Num(d, "h") ?? h) : h,
                        Corner = d != null ? (int)(Msg.Num(d, "corner") ?? 0) : 0,
                        Displays = Choices(m["displays"] as JsonArray),
                        DisplayId = Msg.Str(m, "displayId"),
                    };
                }
                case "mirror_cursor":
                    return Msg.Str(m, "shape") is string shape && shape.Length <= 32 ? s with { CursorShape = shape } : s;
                case "mirror_state":
                    return s with
                    {
                        Control = Msg.Bool(m, "control") ?? s.Control,
                        Typing = Msg.Bool(m, "typing") ?? s.Typing,
                        Locked = Msg.Bool(m, "locked") ?? s.Locked,
                    };
                case "mirror_stop":
                    // An `error` that came first already explained why.
                    return s.Phase == PhoneMirrorPhase.Stopped ? s : s with { Phase = PhoneMirrorPhase.Stopped, StopText = StopText(Msg.Str(m, "reason")) };
                case "error":
                {
                    string? code = Msg.Str(m, "code");
                    if (code == null || !code.StartsWith("mirror_", StringComparison.Ordinal)) return s;
                    return s with { Phase = PhoneMirrorPhase.Stopped, StopText = ErrorText(code, Msg.Str(m, "reason")) };
                }
                default:
                    return s;
            }
        }
    }

    /// <summary>The §8.7 video frame header: 0x03 | u64 BE pts (µs) | flags | Annex-B.</summary>
    public static class MirrorFrame
    {
        public static bool TryParse(ReadOnlySpan<byte> f, out ulong pts, out bool keyframe, out bool parameterSets)
        {
            pts = 0; keyframe = false; parameterSets = false;
            if (f.Length <= 10 || f[0] != PeerBus.BinaryKindVideo) return false;
            for (int i = 1; i <= 8; i++) pts = (pts << 8) | f[i];
            keyframe = (f[9] & 1) != 0;
            parameterSets = (f[9] & 2) != 0;
            return true;
        }
    }

    /// <summary>Smooth playback without source timestamps (like the Mac's): pictures are shown one refresh apart even
    /// when Wi-Fi delivers them in bursts, at most about one frame after they arrive; a growing backlog (a long stall)
    /// starts over at the newest picture. Times in seconds on one clock.</summary>
    public sealed class ArrivalPacer
    {
        public double Interval = 1.0 / 60, Delay = 1.0 / 60;
        private double _last = double.NegativeInfinity;

        /// <summary>When to show a picture that arrived at <paramref name="arrival"/>.</summary>
        public double ShowAt(double arrival)
        {
            double t = Math.Max(arrival + Delay * 0.25, _last + Interval * 0.9);
            if (t - arrival > Delay + 2 * Interval) t = arrival + Delay * 0.25; // backlog: catch up
            _last = t;
            return t;
        }
    }

    /// <summary>§8.7 sink flow control: ack every received frame (asked for with <c>ackEvery: 1</c>). Acking every 10th
    /// frame let the source's 12-frame window fill each cycle, so it skipped frames in bursts during video.</summary>
    public sealed class MirrorAckPolicy
    {
        public const int Every = 1;
        public const long GapMs = 500;
        private int _received;
        private long _lastAck = long.MinValue / 2;

        public bool OnFrame(long nowMs)
        {
            _received++;
            if (_received % Every == 0 || nowMs - _lastAck >= GapMs) { _lastAck = nowMs; return true; }
            return false;
        }

        public void Reset() { _received = 0; _lastAck = long.MinValue / 2; }
    }

    /// <summary>Window → phone mapping (§8.2 conventions).</summary>
    public static class PhoneMirrorGeometry
    {
        /// <summary>Gain the Android target applies to `ptr_scroll px:true`.</summary>
        public const double TargetGain = 1.6;

        /// <summary>Point in the picture (origin top-left) → ptr_abs x/y in 0…1, 4 decimals (§9).</summary>
        public static (double x, double y) Normalize(double px, double py, double width, double height)
        {
            if (width <= 0 || height <= 0) return (0.5, 0.5);
            double x = Math.Clamp(px / width, 0, 1), y = Math.Clamp(py / height, 0, 1);
            return (Math.Round(x, 4), Math.Round(y, 4));
        }

        /// <summary>
        /// Mouse wheel / precision touchpad delta (WPF: +120 per notch, positive = wheel away from the user = content
        /// down) → ptr_scroll. A notch becomes one line (px:false); smaller deltas from precision touchpads become
        /// pixels scaled so the phone's content follows the fingers as seen in the window.
        /// </summary>
        public static (double dx, double dy, bool px) Wheel(int deltaH, int deltaV, double viewWidth, double phoneWidth)
        {
            bool notches = deltaV % 120 == 0 && deltaH % 120 == 0;
            if (notches) return (Math.Round(deltaH / 120.0, 2), Math.Round(-deltaV / 120.0, 2), false);
            double k = viewWidth > 0 && phoneWidth > 0 ? phoneWidth / viewWidth / TargetGain : 1;
            // ~1 WPF unit per device pixel of finger travel on precision touchpads.
            return (Math.Round(deltaH * k, 2), Math.Round(-deltaV * k, 2), true);
        }
    }
}
