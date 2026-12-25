namespace AirBridge.Input
{
    // Pure, platform-free control logic (protocol.md §8.1, §8.6). No Win32, no WPF, no clocks of its own: callers pass
    // the time in milliseconds. Checked by AirBridge.InputTests on any OS.

    /// <summary>
    /// Who controls whom, shared by the controller (hook thread) and the target (its own thread) so they can refuse
    /// control loops (§8.6 "No loops"): this PC never accepts control from a peer it is driving, and never captures
    /// onward while it is itself controlled. Thread-safe.
    /// </summary>
    public sealed class ControlGate
    {
        public static readonly ControlGate Shared = new();

        private readonly object _lock = new();
        private string? _controlling, _controlledBy;
        private bool _acked;

        /// <summary>Peer this PC's own mouse/keyboard currently drives (set by the controller), or null.</summary>
        public string? Controlling
        {
            get { lock (_lock) return _controlling; }
            set { lock (_lock) { _controlling = value; _acked = false; } }
        }

        /// <summary>Peer holding this PC's control lease (set by the target), or null.</summary>
        public string? ControlledBy
        {
            get { lock (_lock) return _controlledBy; }
            set { lock (_lock) _controlledBy = value; }
        }

        /// <summary>Clears <see cref="Controlling"/> only if it still names <paramref name="peer"/>.</summary>
        public void EndControlling(string peer)
        {
            lock (_lock) { if (_controlling == peer) _controlling = null; }
        }

        /// <summary>The target we drive answered: its cursor is up.</summary>
        public void Acked() { lock (_lock) _acked = true; }

        /// <summary>
        /// Target: a ctl_enter from the peer this PC is driving. Someone took the mouse over there and pushed back, so it is let
        /// in (and this PC stops driving it). Only when both crossed at the same moment does one have to give way: the one
        /// with the higher id keeps its own crossing and answers ctl_leave reason "loop".
        /// </summary>
        public bool RefusesEnterFrom(string peer, string self)
        {
            lock (_lock) return _controlling == peer && !_acked && string.CompareOrdinal(self, peer) > 0;
        }

        /// <summary>Target: ptr_*/key/action from <paramref name="peer"/> are dropped and answered with ctl_busy (holder = this PC).</summary>
        public bool RefusesInputFrom(string peer) => Controlling == peer;

        /// <summary>Controller: false while another device's pointer is on this PC; this PC's own mouse takes it back first.</summary>
        public bool MayCapture => ControlledBy == null;
    }

    /// <summary>
    /// Target side (§8.6 "Passing on"): which way each edge of this PC leads while another device's pointer is on it. The
    /// edge it came in by leads back where it came from; every other edge leads where this PC's own arrangement says.
    /// </summary>
    public sealed class Doors
    {
        public enum Way { None, Home, Pass }
        /// <param name="AtOnce">The edge it just came in by: no deliberate push needed to go back.</param>
        public readonly record struct Exit(Way Way, string? To, bool AtOnce);

        private string? _controller;
        private readonly Dictionary<Edge, string> _doors = new(); // edge → device, "" = the controller's own screen
        public Edge Entry { get; private set; }

        /// <param name="from">The device the pointer came from, when that isn't the controller itself.</param>
        /// <param name="again">Back on the same edge because the device beyond it couldn't be reached.</param>
        public void Entered(string controller, Edge edge, string? from, bool again)
        {
            if (controller != _controller || (string.IsNullOrEmpty(from) && !again)) _doors.Clear();
            _controller = controller;
            Entry = edge;
            if (!again) _doors[edge] = from ?? "";
        }

        /// <param name="placed">The device this PC's arrangement has on that edge (connected ones only), or null.</param>
        /// <param name="shared">Everyone on that edge: where another device shares it with the one the pointer came from, its part
        /// leads to it.</param>
        public Exit At(Edge edge, string? placed, ICollection<string>? shared = null)
        {
            if (_controller == null) return default;
            if (_doors.TryGetValue(edge, out var d) && (placed == null || shared == null || placed == (d.Length == 0 ? _controller : d) || !shared.Contains(d.Length == 0 ? _controller : d))) return d.Length == 0 ? new(Way.Home, null, edge == Entry) : new(Way.Pass, d, edge == Entry);
            if (placed == null) return default;
            return placed == _controller ? new(Way.Home, null, false) : new(Way.Pass, placed, false);
        }
    }

    /// <summary>
    /// Putting a device on an edge (§8.1 "Sharing an edge"). A device that joins others there shares the edge with them in equal
    /// parts; making one longer or shorter moves the border to the next one; nobody ever disappears or overlaps.
    /// The same rules on the Mac (Layout.place) and Linux (Layout::set).
    /// </summary>
    public static class Arrange
    {
        public const double Min = 0.1;
        private const double Touch = 0.011;
        private static bool Near(double a, double b) => Math.Abs(a - b) < Touch;
        private static double Mid(PeerPlacement p) => p.Offset + p.Size / 2;
        private static double End(PeerPlacement p) => p.Offset + p.Size;
        private static void Span(PeerPlacement p, double a, double b) { p.Offset = a; p.Size = b - a; }

        /// <returns>The ids whose place changed, the moved one first.</returns>
        public static List<string> Place(IDictionary<string, PeerPlacement> map, string id, Edge? edge, double offset, double size)
        {
            if (!map.TryGetValue(id, out var p)) map[id] = p = new PeerPlacement();
            string? was = p.Edge, now = edge?.ToWire();
            double wasA = p.Offset, wasB = End(p);
            size = Math.Clamp(size, Min, 1);
            offset = Math.Clamp(offset, 0, 1 - size);
            var moved = new List<string> { id };
            List<KeyValuePair<string, PeerPlacement>> On(string e) =>
                map.Where(kv => kv.Key != id && kv.Value.Edge == e).OrderBy(kv => Mid(kv.Value)).ThenBy(kv => kv.Key, StringComparer.Ordinal).ToList();

            if (was != null && was != now)
            {
                // The one next to the gap it leaves takes it.
                var left = On(was);
                var up = left.FirstOrDefault(kv => Near(End(kv.Value), wasA)); var down = left.FirstOrDefault(kv => Near(kv.Value.Offset, wasB));
                if (up.Value != null) { Span(up.Value, up.Value.Offset, wasB); moved.Add(up.Key); }
                else if (down.Value != null) { Span(down.Value, wasA, End(down.Value)); moved.Add(down.Key); }
            }
            p.Edge = now; p.Offset = offset; p.Size = size;
            if (now == null) return moved;
            var others = On(now);
            if (others.Count == 0) return moved;

            if (was != now)
            {
                Parts(others.Append(new(id, p)).OrderBy(kv => Mid(kv.Value)).ThenBy(kv => kv.Key == id ? 1 : 0).ToList(), equal: true);
                moved.AddRange(others.Select(kv => kv.Key));
                return moved;
            }
            double wasMid = (wasA + wasB) / 2, mid = offset + size / 2;
            var before = others.Where(kv => Mid(kv.Value) < wasMid).ToList(); var after = others.Where(kv => Mid(kv.Value) >= wasMid).ToList();
            if (Math.Abs(size - (wasB - wasA)) < 0.005)
            {
                // Moved along the edge: past the middle of another one they change places, otherwise it stops at it.
                if (before.Any(kv => Mid(kv.Value) >= mid) || after.Any(kv => Mid(kv.Value) <= mid))
                {
                    Parts(others.Append(new(id, p)).OrderBy(kv => kv.Key == id ? mid : Mid(kv.Value)).ThenBy(kv => kv.Key == id ? (mid > wasMid ? 1 : 0) : 0.5).ToList(), equal: false);
                    moved.AddRange(others.Select(kv => kv.Key));
                    return moved;
                }
                double lo = before.Count > 0 ? End(before[^1].Value) : 0, hi = after.Count > 0 ? after[0].Value.Offset : 1;
                p.Offset = Math.Clamp(offset, lo, Math.Max(lo, hi - size));
                return moved;
            }
            // Made longer or shorter: the border moves, and the next one with it.
            double a = Math.Max(offset, before.Count * Min), b = Math.Min(offset + size, 1 - after.Count * Min);
            if (b - a < Min) { if (before.Count > 0) a = b - Min; else b = a + Min; }
            Span(p, a, b);
            double at = b, old = wasB;
            foreach (var (key, o) in after)
            {
                double s0 = o.Offset, e0 = End(o);
                if (!Near(s0, old) && s0 >= at) break;
                double e1 = Math.Max(e0, at + Min);
                Span(o, at, e1); moved.Add(key);
                if (Near(e1, e0)) break;
                at = e1; old = e0;
            }
            at = a; old = wasA;
            foreach (var (key, o) in Enumerable.Reverse(before))
            {
                double s0 = o.Offset, e0 = End(o);
                if (!Near(e0, old) && e0 <= at) break;
                double s1 = Math.Min(s0, at - Min);
                Span(o, s1, at); moved.Add(key);
                if (Near(s1, s0)) break;
                at = s1; old = s0;
            }
            return moved;
        }

        private static void Parts(List<KeyValuePair<string, PeerPlacement>> row, bool equal)
        {
            double all = row.Sum(kv => kv.Value.Size), at = 0;
            foreach (var (_, o) in row)
            {
                double part = equal ? 1.0 / row.Count : all > 1 ? o.Size / all : o.Size;
                Span(o, at, Math.Min(1, at + part));
                at += part;
            }
        }

        /// <summary>How much of its edge a device gets: from the end it already holds on to, or around its middle when it is alone.</summary>
        public static (double Offset, double Size) Sized(IDictionary<string, PeerPlacement> map, string id, double size)
        {
            var p = map[id];
            size = Math.Clamp(size, Min, 1);
            var others = map.Where(kv => kv.Key != id && kv.Value.Edge == p.Edge).ToList();
            if (others.Any(kv => Mid(kv.Value) > Mid(p))) return (p.Offset, Math.Min(size, 1 - p.Offset));
            if (others.Count > 0) { size = Math.Min(size, End(p)); return (End(p) - size, size); }
            return (Math.Clamp(Mid(p) - size / 2, 0, 1 - size), size);
        }

        public enum EdgeAlign { Start, Middle, End }

        /// <summary>Offset and size to snap a device to the start, middle, or end of its edge.</summary>
        public static (double Offset, double Size) Aligned(IDictionary<string, PeerPlacement> map, string id, EdgeAlign align)
        {
            var p = map[id];
            double size = Math.Clamp(p.Size, Min, 1.0);
            if (size >= 0.99) size = 0.5;
            double offset = align switch
            {
                EdgeAlign.Start => 0.0,
                EdgeAlign.Middle => (1.0 - size) / 2.0,
                _ => 1.0 - size,
            };
            return (offset, size);
        }

        /// <summary>Which alignment preset matches this placement, or null when full-edge or at a custom offset.</summary>
        public static EdgeAlign? ActiveAlign(PeerPlacement p)
        {
            if (p.Size >= 0.99) return null;
            if (p.Offset <= 0.015) return EdgeAlign.Start;
            if (p.Offset + p.Size >= 0.985) return EdgeAlign.End;
            if (Math.Abs((p.Offset + p.Size / 2.0) - 0.5) <= 0.02) return EdgeAlign.Middle;
            return null;
        }
    }

    /// <summary>"At most once per interval per peer" limiter (ctl_busy every 2 s, §8.6). Not thread-safe.</summary>
    public sealed class PerPeerRateLimit
    {
        private readonly double _intervalMs;
        private readonly Dictionary<string, double> _last = new();

        public PerPeerRateLimit(double intervalMs) { _intervalMs = intervalMs; }

        /// <summary>True (and records the send) if nothing went to <paramref name="peer"/> within the interval.</summary>
        public bool TryAcquire(string peer, double nowMs)
        {
            if (_last.TryGetValue(peer, out double t) && nowMs - t < _intervalMs) return false;
            _last[peer] = nowMs;
            return true;
        }

        public void Forget(string peer) => _last.Remove(peer);

        public void Retain(ISet<string> alive)
        {
            foreach (var k in _last.Keys.Where(k => !alive.Contains(k)).ToList()) _last.Remove(k);
        }
    }

    /// <summary>Peers that refused or did not answer a capture are not captured again for a while (§8.1). Not thread-safe.</summary>
    public sealed class RefusalList
    {
        public const double RefuseMs = 5000;
        /// <summary>No answer in time is mostly a slow moment on the Wi-Fi: try again soon.</summary>
        public const double SlowMs = 1000;
        private readonly Dictionary<string, double> _until = new();

        public void Refuse(string peer, double nowMs, double forMs = RefuseMs) => _until[peer] = nowMs + forMs;

        public bool IsRefused(string peer, double nowMs) => _until.TryGetValue(peer, out double u) && nowMs < u;
    }

    /// <summary>Why a capture ended; decides the notice and whether the peer is refused for a while.</summary>
    public enum CaptureEnd
    {
        /// <summary>The user moved back through the entry edge (controller-side depth estimate).</summary>
        MovedBack,
        /// <summary>No ctl_ack within 600 ms of ctl_enter.</summary>
        NoAck,
        /// <summary>ctl_leave reason "unavailable".</summary>
        Unavailable,
        /// <summary>ctl_leave reason "loop".</summary>
        Loop,
        /// <summary>Anything else (target ctl_leave, hotkey, watchdog, peer gone, ctl_busy, …).</summary>
        Other,
    }

    public static class CaptureEndExt
    {
        /// <summary>Peers that could not or would not take control are not captured again for 5 s.</summary>
        public static bool Refuses(this CaptureEnd e) => e is CaptureEnd.NoAck or CaptureEnd.Unavailable or CaptureEnd.Loop;

        /// <summary>Notice for the user, or null when the end needs no explanation.</summary>
        public static string? Notice(this CaptureEnd e, string name, bool android)
        {
            string hint = android ? (" " + Words.T("Turn on the AirBridge accessibility service on it.")) : "";
            return e switch
            {
                CaptureEnd.NoAck => Words.T("{0} isn't ready to be controlled.{1}", name, hint),
                CaptureEnd.Unavailable => Words.T("{0} can't be controlled right now.{1}", name, hint),
                CaptureEnd.Loop => Words.T("{0} is controlling this PC, so it can't be controlled from here.", name),
                _ => null,
            };
        }

        /// <summary>Maps a ctl_leave "reason" from the target.</summary>
        public static CaptureEnd FromLeaveReason(string? reason) => reason switch
        {
            "unavailable" => CaptureEnd.Unavailable,
            "loop" => CaptureEnd.Loop,
            _ => CaptureEnd.Other,
        };
    }

    /// <summary>
    /// Controller-side state of one capture (§8.1 "Acknowledgement", "Escape is the controller's job"): waits for
    /// ctl_ack, and estimates how deep into the target the cursor is from the deltas it sends, so the way back never
    /// depends on the target. Units are the controller's own pointer units (physical px on Windows).
    /// </summary>
    public sealed class CaptureEscape
    {
        public const double AckTimeoutMs = 1500;
        /// <summary>Moving back this far (DIP; callers scale to px) through the entry edge returns control even if the target says
        /// nothing. It normally does, much sooner (Target.Exits): this is only the net under it.</summary>
        public const double ReturnSlackDip = 200;
        /// <summary>Target extent assumed when the peer reported no screen size (controller units).</summary>
        public const double UnknownExtent = 1200;
        public const double MinExtent = 200;

        private readonly double _startMs;
        private readonly double _slack;

        public Edge PcEdge { get; }
        /// <summary>Target extent along the travel axis, in controller units.</summary>
        public double MaxDepth { get; }
        public bool Acked { get; private set; }
        /// <summary>How far into the target the cursor is (≥ −slack before returning).</summary>
        public double Depth { get; private set; }
        /// <summary>Sideways travel since entry (along the PC edge: +y for left/right, +x for top/bottom).</summary>
        public double Lateral { get; private set; }

        /// <param name="pcEdge">This PC's edge the cursor left through.</param>
        /// <param name="maxDepth">From <see cref="TargetExtent"/>.</param>
        /// <param name="slackPx">Return slack in controller units (40 DIP × monitor scale).</param>
        public CaptureEscape(Edge pcEdge, double maxDepth, double slackPx, double startMs)
        {
            PcEdge = pcEdge;
            MaxDepth = Math.Max(MinExtent, maxDepth);
            _slack = Math.Max(1, slackPx);
            _startMs = startMs;
        }

        /// <summary>
        /// Target extent along the travel axis in controller units: the peer's screen (hello "screen") divided by the
        /// target's gain (1.6 target px per controller unit for Android, 1.0 otherwise); 1200 when unknown.
        /// </summary>
        public static double TargetExtent(Edge pcEdge, string? platform, int screenW, int screenH)
        {
            double gain = platform == "android" ? 1.6 : 1.0;
            int px = pcEdge.IsVertical() ? screenW : screenH;
            return px > 0 ? px / gain : UnknownExtent;
        }

        /// <summary>Another device moves the target's pointer too: this estimate of where it is no longer holds.</summary>
        public bool Shared { get; set; }

        /// <summary>True the first time; later acks are ignored.</summary>
        public bool Ack()
        {
            if (Acked) return false;
            Acked = true;
            return true;
        }

        public bool AckOverdue(double nowMs) => !Acked && nowMs - _startMs > AckTimeoutMs;

        /// <summary>Outward (into the target) component of a delta for this PC edge.</summary>
        public static double Outward(Edge pcEdge, double dx, double dy) => pcEdge switch
        {
            Edge.Left => -dx,
            Edge.Right => dx,
            Edge.Top => -dy,
            _ => dy,
        };

        /// <summary>
        /// Records a delta that was sent to the target. Returns true when the user has moved back through the entry
        /// edge by more than the slack and no remote button is held, i.e. control should return now.
        /// </summary>
        public bool Move(double dx, double dy, bool buttonHeld)
        {
            double d = Outward(PcEdge, dx, dy);
            // At the wall: pushing on counts up, the first move inward starts from the wall again. With a button held (dragging
            // a selection, a window) nothing is a way out.
            Depth = Depth < 0 && d > 0 ? Math.Min(MaxDepth, d) : Math.Min(MaxDepth, Depth + d);
            if (buttonHeld && Depth < 0) Depth = 0;
            Lateral += PcEdge.IsVertical() ? dy : dx;
            return !buttonHeld && !Shared && Depth < -_slack;
        }

        /// <summary>Position along the PC edge where the cursor reappears: entry point plus sideways travel, kept inside the span.</summary>
        public double ReturnAlong(double entryAlong, double spanStart, double spanEnd) =>
            ReturnAlong(entryAlong, Lateral, spanStart, spanEnd);

        public static double ReturnAlong(double entryAlong, double lateral, double spanStart, double spanEnd)
        {
            double lo = Math.Min(spanStart, spanEnd), hi = Math.Max(spanStart, spanEnd);
            return Math.Clamp(entryAlong + lateral, lo, hi);
        }
    }

    /// <summary>
    /// Target-side safety net (§8.6 "No stray state"): the lease is dropped when nothing at all (ping/pong included)
    /// was heard from the holder for 10 s, or when the holder has no ready session any more.
    /// </summary>
    public static class HolderWatch
    {
        public const double SilenceMs = 10000;

        /// <param name="lastHeardMs">Latest time anything arrived from the holder, or null if it has no ready session.</param>
        public static bool ShouldDrop(double? lastHeardMs, double nowMs) =>
            lastHeardMs is not double t || nowMs - t > SilenceMs;
    }

    /// <summary>
    /// Automatic placement of newly seen controllable peers (§8.1 "Edge assignment is explicit"): only a free LEFT or
    /// RIGHT edge, middle half of it (0.25–0.75); top and bottom (taskbar) edges and full-length spans are never chosen
    /// automatically. Everything else is placed by the user in Display Arrangement.
    /// </summary>
    public static class AutoPlacement
    {
        public const double Offset = 0.25, Size = 0.5;

        /// <summary>One-time clean-up of an automatic placement on a full top/bottom edge (it hijacked the taskbar).</summary>
        public static bool ClearFullTopBottom(IDictionary<string, PeerPlacement> map)
        {
            bool changed = false;
            foreach (var p in map.Values)
            {
                if (EdgeExt.Parse(p.Edge) is Edge.Top or Edge.Bottom && p.Size >= 0.999)
                {
                    p.Edge = null;
                    changed = true;
                }
            }
            return changed;
        }

        /// <summary>
        /// Gives each peer not yet in <paramref name="map"/> a free right (preferred) or left edge with the middle span,
        /// or records it unplaced when both are taken. Peers already in the map (placed or deliberately unplaced) are
        /// never touched. Returns true if anything changed.
        /// </summary>
        public static bool AssignNew(IDictionary<string, PeerPlacement> map, IEnumerable<(string Id, string Name)> peers)
        {
            bool changed = false;
            foreach (var (id, name) in peers)
            {
                if (string.IsNullOrEmpty(id) || map.ContainsKey(id)) continue;
                var used = new HashSet<string>(map.Values.Select(v => v.Edge ?? "").Where(e => e.Length > 0));
                string? edge = new[] { Edge.Right, Edge.Left }.Select(e => e.ToWire()).FirstOrDefault(e => !used.Contains(e));
                map[id] = new PeerPlacement { Name = name, Edge = edge, Offset = Offset, Size = Size };
                changed = true;
            }
            return changed;
        }
    }
}
