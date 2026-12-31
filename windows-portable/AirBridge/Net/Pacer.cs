using System;
using System.Collections.Generic;
using System.Linq;

namespace AirBridge.Net
{
    /// <summary>Whether a hand is at a pointer or keyboard between this PC and another device right now (either way).</summary>
    public static class InputActivity
    {
        private static long _at = long.MinValue / 2;

        public static void Note(string? type)
        {
            if (type != null && (type == "key" || type == "ctl_enter" || type.StartsWith("ptr_", StringComparison.Ordinal)))
                System.Threading.Volatile.Write(ref _at, Environment.TickCount64);
        }

        /// <summary>Within the last second and a half.</summary>
        public static bool Busy => Environment.TickCount64 - System.Threading.Volatile.Read(ref _at) < 1500;
    }

    /// <summary>
    /// How much of a file may be on its way at once (docs/protocol.md §6.1 "Files give way"). Everything between two devices goes
    /// through one connection, so a pointer move waits behind all file data sent before it. While a hand is controlling something
    /// only a few milliseconds' worth is let out, worked out from the speed and the delay the acks show; otherwise enough for full
    /// speed, but never seconds' worth. Pure; the same on the Mac and Android. Any thread.
    /// </summary>
    public sealed class Pacer
    {
        /// <summary>Acks this often are asked for in <c>xfer_offer</c>.</summary>
        public const long AckEvery = 128 * 1024;
        /// <summary>Smaller pieces while a hand is controlling: one piece is the least a pointer move can wait.</summary>
        public const int SmallChunk = 64 * 1024;

        private readonly object _gate = new();
        private readonly Queue<(long End, double At)> _marks = new();
        private readonly List<(double At, double Rate)> _rates = new();
        private double _base = double.PositiveInfinity;
        private (long Bytes, double At)? _from;

        /// <summary>The receiver acks as often as asked; older ones only every MiB.</summary>
        public bool Fine;

        public void Sent(long total, double now) { lock (_gate) _marks.Enqueue((total, now)); }

        public void Acked(long total, double now)
        {
            lock (_gate)
            {
                double? last = null;
                while (_marks.Count > 0 && _marks.Peek().End <= total) last = _marks.Dequeue().At;
                if (last is double l) _base = Math.Min(_base, Math.Max(0.001, now - l)); // the way there and back with nothing waiting
                if (_from is not { } f) { _from = (total, now); return; }
                if (now - f.At < 0.25) return;
                _rates.Add((now, (total - f.Bytes) / (now - f.At)));
                _rates.RemoveAll(r => now - r.At > 2);
                _from = (total, now);
            }
        }

        /// <summary>The most that may be unacknowledged.</summary>
        public long Limit(bool busy)
        {
            lock (_gate)
            {
                long least = Fine ? 2 * AckEvery : 5L << 19;
                if (_rates.Count == 0 || double.IsInfinity(_base)) return busy ? Math.Max(least, 1 << 20) : 4 << 20;
                // A hand there: the usual speed, not the best moment's, and next to nothing waiting.
                return busy ? Math.Max(least, (long)(_rates.Average(r => r.Rate) * (_base + 0.008))) : Math.Max(4 << 20, (long)(_rates.Max(r => r.Rate) * (_base + 0.15)));
            }
        }
    }
}
