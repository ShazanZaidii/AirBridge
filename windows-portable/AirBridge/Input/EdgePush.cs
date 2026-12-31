using System;
using System.Collections.Generic;

namespace AirBridge.Input
{
    /// <summary>
    /// Whether a push against a screen edge means "go to the device over there" (protocol.md §8.2 Capture intent), the
    /// same rule as the Mac's. Pure, so AirBridge.InputTests can check it. Fed the outward motion of each event while the
    /// cursor is pinned on the edge, in pixels, with <c>scale</c> = the edge monitor's scale (thresholds are logical px).
    ///
    /// Two ways through, so a deliberate push always crosses (issue #6):
    /// - fast: <c>threshold</c> of outward motion within half a second (a flick into the edge);
    /// - steady: pushing without a break for <see cref="Dwell"/> (a slow, deliberate push that never adds up to the
    ///   threshold in half a second, which used to be ignored however long it went on).
    /// Small backwards jitter from a touchpad doesn't start over (it used to: one pixel inward emptied everything).
    /// Brushing the edge, overshooting it while aiming at something there, stays on this PC.
    /// </summary>
    public sealed class EdgePush
    {
        public const double Window = 0.5;
        /// <summary>A pause longer than this (seconds) ends a steady push.</summary>
        public const double Gap = 0.18;
        /// <summary>Inward motion (logical px) tolerated before the push starts over.</summary>
        public const double Jitter = 6.0;
        /// <summary>The steady push needs at least this much outward motion too (a resting hand drifts a pixel or two).</summary>
        public const double SteadyMin = 14.0;

        /// <summary>How long a steady push takes for a threshold (Easy 60 → 0.25 s, Normal 100 → 0.35 s, Firm 160 → 0.5 s).</summary>
        public static double Dwell(double threshold) => Math.Min(0.6, Math.Max(0.2, 0.1 + threshold * 0.0025));

        public enum Kind { Charging, Cross, Reset }

        private readonly List<(double t, double v)> _samples = new();
        private double? _since, _last;
        private double _total, _inward;

        public bool IsEmpty => _samples.Count == 0 && _since == null;

        public void Clear()
        {
            _samples.Clear();
            _since = _last = null;
            _total = _inward = 0;
        }

        /// <summary>One event: <paramref name="t"/> seconds, <paramref name="push"/> outward px (negative = inward).
        /// <paramref name="level"/> is 0…1 for the glow on the edge.</summary>
        public Kind Feed(double t, double push, double threshold, double scale, out double level)
        {
            scale = scale > 0 ? scale : 1;
            double th = threshold * scale;
            if (push < 0)
            {
                _inward += -push;
                if (_inward > Jitter * scale) { Clear(); level = 0; return Kind.Reset; }
                level = Level(t, th, scale);
                return Kind.Charging;
            }
            if (push == 0) { level = Level(t, th, scale); return Kind.Charging; }
            if (_last is double l && t - l > Gap) _since = null;
            if (_since == null) { _since = t; _total = 0; _inward = 0; }
            _last = t;
            _total += push;
            _samples.Add((t, push));
            _samples.RemoveAll(s => t - s.t > Window);
            double sum = 0;
            foreach (var s in _samples) sum += s.v;
            if (sum >= th || (_since is double st && t - st >= Dwell(threshold) && _total >= SteadyMin * scale))
            {
                Clear();
                level = 1;
                return Kind.Cross;
            }
            level = Level(t, th, scale);
            return Kind.Charging;
        }

        /// <summary>No events for a while: the fast path's motion ages out, a steady push ends after a pause. True = nothing left.</summary>
        public bool Tick(double t)
        {
            _samples.RemoveAll(s => t - s.t > Window);
            if (_last is double l && t - l > Gap) { _since = null; _total = 0; }
            if (_samples.Count == 0 && _since == null) { Clear(); return true; }
            return false;
        }

        private double Level(double t, double th, double scale)
        {
            double fast = 0;
            foreach (var s in _samples) if (t - s.t <= Window) fast += s.v;
            fast /= th;
            double steady = 0;
            if (_since is double st) steady = Math.Min((t - st) / Dwell(th / scale), _total / (SteadyMin * scale));
            return Math.Min(1, Math.Max(fast, steady));
        }
    }
}
