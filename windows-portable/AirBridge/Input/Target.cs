using System.IO;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace AirBridge.Input
{
    /// <summary>
    /// Remote → PC (§8.1–8.6): injects ptr_*/key/action with SendInput on a dedicated thread under a single
    /// control lease (§8.6), handles ctl_enter/ctl_leave, sends ctl_leave when the cursor is pushed back out
    /// through the entry edge, and releases everything a peer holds whenever it loses the lease.
    ///
    /// Lease: ctl_enter always takes it (pre-empting the holder, who gets ctl_leave with its entry edge + current
    /// rel). Input from a peer while nobody holds it takes an implicit lease that expires after 1500 ms without
    /// input. Input from a non-holder is dropped and answered with ctl_busy at most once per 2 s per peer.
    /// key_state is never subject to the lease. mirror_start is answered with mirror_stop (no mirror source on
    /// Windows yet).
    ///
    /// No loops (§8.6): while this PC drives peer P (<see cref="ControlGate.Controlling"/>), a ctl_enter from P is
    /// answered with ctl_leave reason "loop" and P's input with ctl_busy (holder = this PC), at most once per 2 s.
    /// No stray state (§8.6): the lease and everything the holder pressed are released as soon as its session starts
    /// closing (<see cref="OnSessionEnded"/>), when it leaves the peer list, when it has no ready session, and after
    /// 10 s with nothing at all (ping/pong included) heard from it. While the workstation is locked, ctl_enter is
    /// answered with ctl_leave reason "unavailable".
    ///
    /// Pointer gain: ptr_move deltas are treated as logical (96-dpi) pixels: injected px = d × monitorScale × TargetPointerGain.
    /// rel: fraction along the bounding box of all monitors (top→bottom for left/right, left→right for top/bottom).
    /// </summary>
    internal sealed class Target
    {
        private const int EntryInset = 2;
        private const int SM_SWAPBUTTON = 23;
        private const double ImplicitLeaseMs = 1500;
        /// <summary>A key held on one device while another one points.</summary>
        private const double HeldKeyMs = 60_000;
        private const double BusyIntervalMs = 2000;

        private readonly BlockingCollection<Action> _q = new(new ConcurrentQueue<Action>());
        private Thread? _thread;
        private readonly Action<string> _onEnter;
        private readonly Action<string?, bool> _onLease;

        // target-thread state
        private string? _controller;        // lease holder
        private bool _explicit;             // lease came from ctl_enter
        private double _lastInputMs;        // last admitted input from the holder
        private long _lastHeardTick;        // TickCount64 of the last message of any kind from the holder
        private double _nextAliveCheckMs;
        private readonly PerPeerRateLimit _busy = new(BusyIntervalMs);
        private volatile bool _unavailable; // workstation locked: cannot take control
        private Edge _entryEdge;
        private readonly Doors _doors = new();
        private readonly EdgePush _push = new();    // a deliberate push out of this PC, onto the next device (§8.6)
        private Edge? _pushEdge;
        private volatile Dictionary<string, PeerPlacement> _placements = Layout.Snapshot();
        private double _cx, _cy;
        private bool _havePos;
        private double _wheelRemX, _wheelRemY;
        private List<MonitorInfo> _mons = new();
        private IRect _union;
        private Dictionary<Edge, List<EdgeSegment>> _outer = new();
        private readonly Stopwatch _clock = Stopwatch.StartNew();
        private double _nextMonRefreshMs;
        private volatile LayoutData _settings = Layout.Settings();

        private sealed class Held
        {
            public readonly HashSet<int> Keys = new();
            public readonly bool[] Buttons = new bool[3];
        }
        private readonly Dictionary<string, Held> _held = new();
        private readonly DragGhostState _ghost = new(); // §8.8 carried drag shown next to our cursor

        /// <param name="onEnter">Called (on the target thread) when a remote peer takes this PC's lease.</param>
        /// <param name="onLease">Called (on the target thread) with (holderId, explicit) whenever the lease changes.</param>
        public Target(Action<string> onEnter, Action<string?, bool> onLease)
        {
            _onEnter = onEnter;
            _onLease = onLease;
        }

        public void Start()
        {
            if (_thread != null) return;
            Layout.Changed += OnLayoutChanged;
            _thread = new Thread(Run) { IsBackground = true, Name = "AirBridge input target", Priority = ThreadPriority.AboveNormal };
            _thread.Start();
        }

        public void Stop()
        {
            Layout.Changed -= OnLayoutChanged;
            if (_thread == null) return;
            Post(ReleaseAllPeers);
            _q.CompleteAdding();
            _thread.Join(2000);
            _thread = null;
        }

        private void OnLayoutChanged() { _settings = Layout.Settings(); _placements = Layout.Snapshot(); }

        public void Handle(string peerId, JsonObject msg) => Post(() => Dispatch(peerId, msg));

        /// <summary>Drop the lease and release everything (session lock, shutdown). Thread-safe.</summary>
        public void ReleaseAll() => Post(ReleaseAllPeers);

        public void OnPeersChanged(IReadOnlyList<PeerInfo> peers)
        {
            var alive = new HashSet<string>(peers.Select(p => p.Id));
            Post(() =>
            {
                if (_ghost.Shown is { } g && !alive.Contains(g.From)) ApplyGhost(_ghost.PeerGone(g.From));
                if (_controller != null && !alive.Contains(_controller)) EndLease();
                foreach (var id in _held.Keys.Where(k => !alive.Contains(k)).ToList()) Release(id);
                _busy.Retain(alive);
            });
        }

        /// <summary>The peer's ready session started closing (bye, Disconnect, forget, liveness, socket error, quit). Thread-safe.</summary>
        public void OnSessionEnded(string peerId) => Post(() =>
        {
            ApplyGhost(_ghost.PeerGone(peerId));
            if (_controller == peerId) EndLease();
            Release(peerId);
            _busy.Forget(peerId);
        });

        /// <summary>Workstation locked/unlocked: while locked, ctl_enter is refused with reason "unavailable". Thread-safe.</summary>
        public void SetUnavailable(bool unavailable) => _unavailable = unavailable;

        private void Post(Action a)
        {
            if (_q.IsAddingCompleted) return;
            try { _q.TryAdd(a); } catch (InvalidOperationException) { }
        }

        private void Run()
        {
            DpiBootstrap.EnterThread();
            while (!_q.IsCompleted)
            {
                // Wake up periodically only while a lease is held (implicit expiry, holder silence).
                int timeout = _controller == null ? Timeout.Infinite : _explicit ? 1000 : 200;
                try
                {
                    if (_q.TryTake(out var a, timeout)) a();
                    ExpireImplicitLease();
                    CheckHolderAlive();
                }
                catch (InvalidOperationException) { break; } // completed while waiting
                catch (Exception ex) { Debug.WriteLine($"input target: {ex}"); }
            }
        }

        private double Now => _clock.Elapsed.TotalMilliseconds;

        // ---------------------------------------------------------------- lease (§8.6)

        private void SetLease(string peer, bool isExplicit)
        {
            bool newHolder = _controller != peer;
            _controller = peer;
            _explicit = isExplicit;
            _toldShared = false;
            if (isExplicit) WheelLines.Borrow(); // before the first scroll, not with it
            _lastInputMs = Now;
            _lastHeardTick = Environment.TickCount64;
            ControlGate.Shared.ControlledBy = peer;
            if (newHolder) _onEnter(peer); // if this PC is itself controlling something, take the cursor back first
            _onLease(peer, isExplicit);
        }

        /// <summary>Releases the lease and everything the holder pressed.</summary>
        private void EndLease()
        {
            var old = _controller;
            if (old == null) return;
            ApplyGhost(_ghost.Leave(old));
            _controller = null;
            _explicit = false;
            ControlGate.Shared.ControlledBy = null;
            Release(old);
            WelcomeKeyboard(null, "");
            WheelLines.GiveBack();
            _onLease(null, false);
        }

        /// <summary>§8.6 safety net: the holder has no ready session, or nothing at all came from it for 10 s.</summary>
        private void CheckHolderAlive()
        {
            var holder = _controller;
            if (holder == null || Now < _nextAliveCheckMs) return;
            _nextAliveCheckMs = Now + 500;
            long transport = PeerBus.LastReceivedTick(holder);
            double? last = transport < 0 ? null : Math.Max(transport, _lastHeardTick);
            if (!HolderWatch.ShouldDrop(last, Environment.TickCount64)) return;
            AirBridge.Net.Log.Info(transport < 0 ? "input target: lease holder has no session; releasing"
                                          : "input target: nothing from the lease holder for 10 s; releasing");
            EndLease();
        }

        private void ExpireImplicitLease()
        {
            if (_controller != null && !_explicit && Now - _lastInputMs > (_held.TryGetValue(_controller, out var h) && h.Keys.Count > 0 ? HeldKeyMs : ImplicitLeaseMs)) EndLease();
        }

        private bool _toldShared;

        /// <summary>Every device may use its trackpad, mouse and keys here at the same time (§8.6 "Together"): one hand can point on
        /// the phone while the other types on a computer. The lease only says whose pointer came in through an edge. The one thing
        /// refused is input from a device this PC is driving itself.</summary>
        private bool Admit(string peer, string type)
        {
            if (ControlGate.Shared.RefusesInputFrom(peer))
            {
                // Loop guard (§8.6): this PC is driving `peer`, so its trackpad/keyboard must not drive us back.
                if (_busy.TryAcquire(peer, Now))
                {
                    var self = Msg.Of("ctl_busy");
                    self["holder"] = NetHooks.LocalName();
                    Send(peer, self);
                }
                return false;
            }
            ExpireImplicitLease();
            if (_controller == null) { SetLease(peer, isExplicit: false); return true; }
            if (_controller == peer) { _lastInputMs = Now; return true; }
            if (!_explicit) _lastInputMs = Now; // both are at it
            else if (!_toldShared && type is "ptr_move" or "ptr_abs")
            {
                // The holder reckons where its pointer is from its own moves; from now on that is wrong.
                _toldShared = true;
                var ack = Msg.Of("ctl_ack");
                ack["shared"] = true;
                Send(_controller, ack);
            }
            return true;
        }

        /// <summary>The holder is being pre-empted: an edge controller learns where its cursor was (ctl_leave edge/rel)
        /// and what it held is released (§8.6).</summary>
        private void PreemptHolder()
        {
            var old = _controller;
            if (old == null) return;
            if (_explicit)
            {
                RefreshMonitors(force: false);
                SyncPos();
                var leave = Msg.Of("ctl_leave");
                leave["edge"] = _entryEdge.ToWire();
                leave["rel"] = Math.Round(CurrentRel(_entryEdge), 4);
                Send(old, leave);
                Release(old);
            } // a trackpad or mirror that was in use goes on alongside
            ApplyGhost(_ghost.Leave(old));
            _controller = null;
            ControlGate.Shared.ControlledBy = null;
        }

        // ---------------------------------------------------------------- any keyboard (§8.6)

        private string? _guest;       // the computer whose keyboard also types here…
        private string _guestFor = ""; // …while this holder's pointer is here
        private double _pointerAt;

        /// <summary><paramref name="holder"/>'s pointer came here through <paramref name="through"/>: the keyboard there types
        /// here too. null = that is over.</summary>
        private void WelcomeKeyboard(string? through, string holder)
        {
            if (_guest != null && _guest != through) { Release(_guest); TellGuest(false); }
            _guest = null;
            if (string.IsNullOrEmpty(through) || through == holder || PeerDirectory.Find(through)?.Caps.Contains("kb_guest") != true) return;
            _guest = through; _guestFor = holder; _pointerAt = Now;
            TellGuest(true);
        }

        private void TellGuest(bool on)
        {
            if (_guest == null) return;
            var m = Msg.Of("kb_here");
            m["on"] = on;
            if (on) m["for"] = _guestFor;
            Send(_guest, m);
        }

        private double CurrentRel(Edge e)
        {
            var u = _union;
            double r = e.IsVertical()
                ? (Math.Floor(_cy) - u.Top) / Math.Max(1.0, u.Height - 1)
                : (Math.Floor(_cx) - u.Left) / Math.Max(1.0, u.Width - 1);
            return Math.Clamp(r, 0, 1);
        }

        private void Dispatch(string peer, JsonObject m)
        {
            if (peer == _controller) _lastHeardTick = Environment.TickCount64;
            string? t = Msg.Str(m, "t");
            switch (t)
            {
                case "ctl_enter": Enter(peer, m); return;
                case "ctl_leave":
                    if (_controller == peer) EndLease();
                    else Release(peer);
                    return;
                case "drag_carry":
                case "drag_drop":
                case "drag_cancel":
                    DragMessage(peer, t, m); // §8.8: explicit holder only; never lease input
                    return;
                case "key_state": return; // never subject to the lease; nothing to show on Windows
                case "ctl_busy": return;  // controller-side message, handled by the Controller
                case "mirror_start":
                case "mirror_key":
                case "mirror_ack":
                case "mirror_stop":
                    // We are the source (§8.7). Without a working capture and encoder MirrorSource answers mirror_start with
                    // mirror_stop and an error, so the sink never waits.
                    MirrorSource.Handle(peer, t, m);
                    return;
                case "mirror_info":
                    return;
                case "ptr_move":
                case "ptr_abs":
                case "ptr_scroll":
                case "ptr_btn":
                case "ptr_click":
                case "key":
                case "action":
                    if (Msg.Str(m, "for") is { } holder)
                    {
                        if (peer == _guest && holder == _controller) { if (t == "key") Key(peer, m); else if (t == "action") DoAction(Msg.Str(m, "name")); }
                        else { var off = Msg.Of("kb_here"); off["on"] = false; Send(peer, off); }
                        return;
                    }
                    if (!Admit(peer, t!)) return;
                    if (_guest != null && peer == _guestFor && t!.StartsWith("ptr_"))
                    {
                        // The hand is back at this pointer after a pause: so is the keyboard next to it.
                        if (Now - _pointerAt > 1500) TellGuest(true);
                        _pointerAt = Now;
                    }
                    break;
                default:
                    return;
            }

            switch (t)
            {
                case "ptr_move": Move(peer, Msg.Num(m, "dx") ?? 0, Msg.Num(m, "dy") ?? 0); break;
                case "ptr_abs":
                    if (Msg.Num(m, "x") is double ax && Msg.Num(m, "y") is double ay) MoveAbs(peer, ax, ay);
                    break;
                case "ptr_scroll": Scroll(Msg.Num(m, "dx") ?? 0, Msg.Num(m, "dy") ?? 0, Msg.Bool(m, "px") ?? false); break;
                case "ptr_btn":
                    if (Msg.Num(m, "b") is double b && Msg.Bool(m, "down") is bool down) Button(peer, (int)b, down);
                    break;
                case "ptr_click":
                    Click((int)(Msg.Num(m, "b") ?? 0), (int)(Msg.Num(m, "n") ?? 1));
                    break;
                case "key": Key(peer, m); break;
                case "action": DoAction(Msg.Str(m, "name")); break;
            }
        }

        // ---------------------------------------------------------------- carried drag (§8.8)

        /// <summary>The ghost follows our cursor; the files come as a normal transfer (§6), saved to Downloads\AirBridge
        /// Transfers like any other. Dropping straight into the Explorer window under the cursor is not attempted: there
        /// is no reliable way to learn its folder from here.</summary>
        private void DragMessage(string peer, string t, JsonObject m)
        {
            double? rawId = Msg.Num(m, "id");
            long id = rawId is double d && double.IsFinite(d) && d >= 0 && d < 9e15 ? (long)d : -1;
            switch (t)
            {
                case "drag_carry":
                    if (DragGhostState.Parse(peer, m) is { } info) ApplyGhost(_ghost.Carry(peer, _explicit ? _controller : null, info));
                    break;
                case "drag_drop": ApplyGhost(_ghost.Drop(peer, id)); break;
                default: ApplyGhost(_ghost.Cancel(peer, id)); break;
            }
        }

        private void ApplyGhost(DragGhostState.Effect e)
        {
            if (e.Kind == DragGhostState.Kind.None) return;
            if (!NativeMethods.GetCursorPos(out var p)) p = new NativeMethods.POINT { x = (int)_cx, y = (int)_cy };
            switch (e.Kind)
            {
                case DragGhostState.Kind.Show when e.Info != null:
                    DragGhost.Show(e.Info, p.x, p.y);
                    break;
                case DragGhostState.Kind.Hide:
                    DragGhost.Hide();
                    break;
                case DragGhostState.Kind.Dropped when e.Info != null:
                    var i = e.Info;
                    string from = ControlState.NameOf(i.From);
                    string note = i.Count == 1 && i.FirstName.Length > 0 ? Words.T("Receiving {0} from {1}", i.FirstName, from) : Words.T("Receiving {0} items from {1}", i.Count, from);
                    DragGhost.Dropped(note, p.x, p.y);
                    break;
            }
        }

        // ---------------------------------------------------------------- geometry

        private void RefreshMonitors(bool force)
        {
            double now = _clock.Elapsed.TotalMilliseconds;
            if (!force && now < _nextMonRefreshMs && _mons.Count > 0) return;
            _nextMonRefreshMs = now + 2000;
            _mons = Monitors.Enumerate();
            _union = Monitors.Union(_mons);
            _outer = new Dictionary<Edge, List<EdgeSegment>>();
            foreach (Edge e in Enum.GetValues<Edge>()) _outer[e] = Monitors.OuterSegments(_mons, e);
        }

        private void SyncPos()
        {
            if (!NativeMethods.GetCursorPos(out var p)) return;
            if (!_havePos || Math.Abs(p.x - Math.Floor(_cx)) > 1 || Math.Abs(p.y - Math.Floor(_cy)) > 1)
            {
                _cx = p.x + 0.5; _cy = p.y + 0.5; _havePos = true;
            }
        }

        private void Enter(string peer, JsonObject m)
        {
            if (ControlGate.Shared.RefusesEnterFrom(peer, NetHooks.LocalId()))
            {
                // Both crossed onto each other at the same moment (§8.6): ours stands.
                var loop = Msg.Of("ctl_leave");
                loop["reason"] = "loop";
                Send(peer, loop);
                return;
            }
            if (_unavailable)
            {
                // Locked workstation: SendInput can't reach the secure desktop. Say so instead of a silent capture.
                var no = Msg.Of("ctl_leave");
                no["reason"] = "unavailable";
                Send(peer, no);
                return;
            }
            // We were driving it: whoever sits there took the mouse and came over. The last hand wins.
            ControlGate.Shared.EndControlling(peer);
            // A person physically pushing a cursor over always wins (§8.6).
            if (_controller != null && _controller != peer) PreemptHolder();
            _busy.Forget(peer);
            RefreshMonitors(force: true);
            SyncPos();
            _entryEdge = EdgeExt.Parse(Msg.Str(m, "edge")) ?? Edge.Left;
            _doors.Entered(peer, _entryEdge, Msg.Str(m, "from"), Msg.Bool(m, "again") == true);
            ResetPush();
            SetLease(peer, isExplicit: true);
            WelcomeKeyboard(Msg.Str(m, "from"), peer);
            double rel = Math.Clamp(Msg.Num(m, "rel") ?? 0.5, 0, 1);

            bool vertical = _entryEdge.IsVertical();
            double along = vertical ? _union.Top + rel * (_union.Height - 1) : _union.Left + rel * (_union.Width - 1);
            var segs = _outer[_entryEdge];
            EdgeSegment? best = null;
            double bestScore = double.MaxValue;
            foreach (var s in segs)
            {
                double dist = along < s.From ? s.From - along : along >= s.To ? along - (s.To - 1) : 0;
                // Prefer the outermost segment covering the point.
                double outward = _entryEdge switch
                {
                    Edge.Left => s.Fixed - _union.Left,
                    Edge.Right => _union.Right - s.Fixed,
                    Edge.Top => s.Fixed - _union.Top,
                    _ => _union.Bottom - s.Fixed,
                };
                double score = dist * 100000 + outward;
                if (score < bestScore) { bestScore = score; best = s; }
            }
            double x, y;
            if (best is EdgeSegment b)
            {
                double a = Math.Clamp(along, b.From, b.To - 1);
                (x, y) = _entryEdge switch
                {
                    Edge.Left => ((double)(b.Fixed + EntryInset), a),
                    Edge.Right => ((double)(b.Fixed - 1 - EntryInset), a),
                    Edge.Top => (a, (double)(b.Fixed + EntryInset)),
                    _ => (a, (double)(b.Fixed - 1 - EntryInset)),
                };
            }
            else { x = _union.Left + _union.Width / 2.0; y = _union.Top + _union.Height / 2.0; }

            var c = Monitors.ClampToNearest(_mons, x, y);
            _cx = c.x + 0.5; _cy = c.y + 0.5; _havePos = true;
            MoveCursorTo(c.x, c.y);
            // §8.1: tell the controller the cursor is shown and input can be injected, so it keeps the capture.
            Send(peer, Msg.Of("ctl_ack"));
        }

        private void Move(string peer, double dx, double dy)
        {
            RefreshMonitors(force: false);
            if (_mons.Count == 0) return;
            SyncPos();
            var cur = Monitors.At(_mons, _cx, _cy) ?? Monitors.ClampToNearest(_mons, _cx, _cy).mon;
            double gain = cur.Scale * Math.Clamp(_settings.TargetPointerGain, 0.1, 10);
            double nx = _cx + dx * gain, ny = _cy + dy * gain;

            if (Monitors.At(_mons, nx, ny) == null)
            {
                if (peer == _controller && _explicit)
                {
                    foreach (var e in Edges)
                        if (LeavesThrough(e, cur, nx, ny, out double rel) && Exits(peer, e, rel, cur, nx, ny)) return;
                }
                var c = Monitors.ClampToNearest(_mons, nx, ny);
                // keep the sub-pixel part along the free axis so slow slides along an edge still progress
                nx = Math.Clamp(nx, c.mon.Bounds.Left, c.mon.Bounds.Right - 0.001);
                ny = Math.Clamp(ny, c.mon.Bounds.Top, c.mon.Bounds.Bottom - 0.001);
            }
            else if (_pushEdge is Edge pe)
            {
                // Away from the edge again: a pixel of jitter is fine, more starts the push over.
                double inward = pe switch { Edge.Left => dx, Edge.Right => -dx, Edge.Top => dy, _ => -dy };
                if (inward > 0 && _push.Feed(Now / 1000, -inward, 100, cur.Scale, out _) == EdgePush.Kind.Reset) ResetPush();
            }
            _cx = nx; _cy = ny;
            MoveCursorTo((int)Math.Floor(_cx), (int)Math.Floor(_cy));
        }

        private static readonly Edge[] Edges = { Edge.Left, Edge.Right, Edge.Top, Edge.Bottom };

        /// <summary>The push (logical px within half a second) that takes the pointer back where it came from.</summary>
        private const double BackThreshold = 60;

        private void ResetPush()
        {
            if (_pushEdge == null) return;
            _pushEdge = null;
            _push.Clear();
            EdgeIndicator.Hide();
        }

        /// <summary>The connected device this PC's arrangement has on an edge (its controller counts too), if crossing there is on.</summary>
        private string? PlacedOn(Edge e, double rel)
        {
            if (!_settings.EdgeCaptureEnabled(e)) return null;
            var here = _placements.Where(kv => kv.Value.Edge == e.ToWire()).ToList();
            if (here.Count == 0) return null;
            // Alone it has the whole edge for a pointer that is passing on; sharing it, everyone has their part.
            string id = here.Count == 1 ? here[0].Key
                : here.OrderBy(kv => Math.Max(0, Math.Max(kv.Value.Offset - rel, rel - kv.Value.Offset - kv.Value.Size))).First().Key;
            return id == _controller || PeerDirectory.Find(id)?.Caps.Contains("ctl_target") == true ? id : null;
        }

        /// <summary>
        /// The holder's pointer pushes out through <paramref name="e"/> (§8.6 "Passing on"). Back where it came from after a light
        /// push (so reaching for a scroll bar or a close button at that edge stays here); towards any other device after the same
        /// deliberate push as from this PC's own mouse. True = it is gone.
        /// </summary>
        private bool Exits(string peer, Edge e, double rel, MonitorInfo cur, double nx, double ny)
        {
            var exit = _doors.At(e, PlacedOn(e, rel), _placements.Where(kv => kv.Value.Edge == e.ToWire()).Select(kv => kv.Key).ToList());
            if (exit.Way == Doors.Way.None) return false;
            // Dragging something (a selection, a window, a snip) to the edge is never a way out.
            if (_held.Values.Any(h => h.Buttons.Any(b => b))) return false;
            if (!exit.AtOnce && exit.Way == Doors.Way.Pass && PeerDirectory.Find(peer)?.Caps.Contains("ctl_pass") != true) return false;
            if (!exit.AtOnce && _ghost.Shown != null) return false; // carrying files: they go back or drop here
            {
                if (_pushEdge != e) { ResetPush(); _pushEdge = e; }
                var b2 = cur.Bounds;
                double over = e switch { Edge.Left => b2.Left - nx, Edge.Right => nx - b2.Right, Edge.Top => b2.Top - ny, _ => ny - b2.Bottom };
                int t = Math.Max(2, (int)Math.Round(4 * cur.Scale));
                var bar = e switch
                {
                    Edge.Left => new IRect(b2.Left, b2.Top, b2.Left + t, b2.Bottom),
                    Edge.Right => new IRect(b2.Right - t, b2.Top, b2.Right, b2.Bottom),
                    Edge.Top => new IRect(b2.Left, b2.Top, b2.Right, b2.Top + t),
                    _ => new IRect(b2.Left, b2.Bottom - t, b2.Right, b2.Bottom),
                };
                if (_push.Feed(Now / 1000, Math.Max(0, over), exit.AtOnce ? BackThreshold : LayoutData.ThresholdFor(_settings.CaptureStrength), cur.Scale, out double level) != EdgePush.Kind.Cross)
                {
                    EdgeIndicator.Charge(bar, level);
                    return false;
                }
                _pushEdge = null;
                EdgeIndicator.Flash(bar);
            }
            var leave = Msg.Of("ctl_leave");
            leave["edge"] = e.ToWire();
            if (exit.Way == Doors.Way.Pass)
            {
                leave["to"] = exit.To;
                if (_placements.TryGetValue(exit.To!, out var pl) && pl.Edge == e.ToWire()) rel = Math.Clamp((rel - pl.Offset) / pl.Size, 0, 1);
                leave["rel"] = Math.Round(rel, 4);
                string passTo = exit.To!;
                string passName = ControlState.NameOf(passTo);
                ThreadPool.QueueUserWorkItem(_ => Phone.PhoneUnlocker.TryOfferOnCross(passTo, passName));
            }
            else
            {
                leave["home"] = true;
                // The edge it came in by lines up with where the controller's cursor left; any other with the side it has this PC on.
                if (e == _doors.Entry) leave["rel"] = Math.Round(rel, 4);
                else
                {
                    if (_placements.TryGetValue(peer, out var pl) && pl.Edge == e.ToWire()) rel = Math.Clamp((rel - pl.Offset) / pl.Size, 0, 1);
                    leave["across"] = Math.Round(rel, 4);
                }
            }
            AirBridge.Net.Log.Info($"pointer: {ControlState.NameOf(peer)}'s left by the {e.ToWire()} edge, {(exit.To is { } to ? "on to " + ControlState.NameOf(to) : "home")}");
            Send(peer, leave);
            EndLease();
            return true;
        }

        /// <summary>This PC's own mouse pushes out while another device's pointer is here: the hand at this PC wins. The holder
        /// gets its cursor back, then <paramref name="then"/> runs.</summary>
        public void YieldToLocal(Action then) => Post(() =>
        {
            if (_controller is { } old)
            {
                if (_explicit)
                {
                    var leave = Msg.Of("ctl_leave");
                    leave["home"] = true;
                    Send(old, leave);
                }
                EndLease();
            }
            then();
        });

        /// <summary>
        /// ptr_abs (§8.2): x/y ∈ [0,1] normalised to the mirrored display when <paramref name="peer"/> is the screen-mirror
        /// sink (§8.7), otherwise to the primary display. No gain. Injected as an absolute virtual-desk move.
        /// </summary>
        private void MoveAbs(string peer, double x, double y)
        {
            if (double.IsNaN(x) || double.IsNaN(y)) return;
            double left, top, width, height;
            if (MirrorSource.MirroredDisplay(peer) is { } md) { left = md.Left; top = md.Top; width = md.Width; height = md.Height; }
            else
            {
                RefreshMonitors(force: false);
                if (_mons.Count == 0) return;
                var prim = _mons.FirstOrDefault(mm => mm.Primary) ?? _mons[0];
                var b = prim.Bounds;
                left = b.Left; top = b.Top; width = b.Width; height = b.Height;
            }
            double px = left + Math.Clamp(x, 0, 1) * (width - 1);
            double py = top + Math.Clamp(y, 0, 1) * (height - 1);
            _cx = px + 0.5; _cy = py + 0.5; _havePos = true;
            MoveCursorTo((int)Math.Round(px), (int)Math.Round(py));
        }

        private bool LeavesThrough(Edge e, MonitorInfo cur, double nx, double ny, out double rel)
        {
            rel = 0;
            var b = cur.Bounds;
            bool beyond = e switch
            {
                Edge.Left => nx < b.Left,
                Edge.Right => nx >= b.Right,
                Edge.Top => ny < b.Top,
                _ => ny >= b.Bottom,
            };
            if (!beyond) return false;
            bool vertical = e.IsVertical();
            int along = (int)Math.Floor(vertical ? Math.Clamp(ny, b.Top, b.Bottom - 1) : Math.Clamp(nx, b.Left, b.Right - 1));
            int fixedCoord = e switch { Edge.Left => b.Left, Edge.Right => b.Right, Edge.Top => b.Top, _ => b.Bottom };
            foreach (var s in _outer[e])
            {
                if (s.Fixed != fixedCoord || along < s.From || along >= s.To || s.Monitor != b) continue;
                rel = vertical
                    ? (along - _union.Top) / Math.Max(1.0, _union.Height - 1)
                    : (along - _union.Left) / Math.Max(1.0, _union.Width - 1);
                rel = Math.Clamp(rel, 0, 1);
                return true;
            }
            return false;
        }

        private void MoveCursorTo(int x, int y)
        {
            var u = _union;
            if (u.Width > 1 && u.Height > 1)
            {
                // Normalised virtual-desk coordinates; ceil() so Windows' floor(n*W/65536) lands on the intended pixel.
                int nx = (int)Math.Clamp(Math.Ceiling((x - u.Left) * 65536.0 / u.Width), 0, 65535);
                int ny = (int)Math.Clamp(Math.Ceiling((y - u.Top) * 65536.0 / u.Height), 0, 65535);
                var inp = new NativeMethods.INPUT[1];
                inp[0].type = NativeMethods.INPUT_MOUSE;
                inp[0].U.mi = new NativeMethods.MOUSEINPUT
                {
                    dx = nx, dy = ny,
                    dwFlags = NativeMethods.MOUSEEVENTF_MOVE | NativeMethods.MOUSEEVENTF_ABSOLUTE | NativeMethods.MOUSEEVENTF_VIRTUALDESK,
                };
                if (NativeMethods.SendInput(1, inp, NativeMethods.INPUT.Size) == 1) { FollowGhost(x, y); return; }
            }
            NativeMethods.SetCursorPos(x, y); // UIPI-blocked or degenerate desktop
            FollowGhost(x, y);
        }

        private void FollowGhost(int x, int y)
        {
            if (_ghost.Shown != null) DragGhost.Move(x, y);
        }

        // ---------------------------------------------------------------- pointer buttons / wheel

        private Held HeldFor(string peer)
        {
            if (!_held.TryGetValue(peer, out var h)) _held[peer] = h = new Held();
            return h;
        }

        private static uint ButtonFlag(int b, bool down)
        {
            if (NativeMethods.GetSystemMetrics(SM_SWAPBUTTON) != 0 && b < 2) b = 1 - b; // b is "primary/secondary"
            return b switch
            {
                0 => down ? NativeMethods.MOUSEEVENTF_LEFTDOWN : NativeMethods.MOUSEEVENTF_LEFTUP,
                1 => down ? NativeMethods.MOUSEEVENTF_RIGHTDOWN : NativeMethods.MOUSEEVENTF_RIGHTUP,
                _ => down ? NativeMethods.MOUSEEVENTF_MIDDLEDOWN : NativeMethods.MOUSEEVENTF_MIDDLEUP,
            };
        }

        private static NativeMethods.INPUT MouseInput(uint flags, int data = 0)
        {
            var i = new NativeMethods.INPUT { type = NativeMethods.INPUT_MOUSE };
            i.U.mi = new NativeMethods.MOUSEINPUT { dwFlags = flags, mouseData = unchecked((uint)data) };
            return i;
        }

        private void Button(string peer, int b, bool down)
        {
            if (b < 0 || b > 2) return;
            var h = HeldFor(peer);
            if (h.Buttons[b] == down) return;
            h.Buttons[b] = down;
            NativeMethods.SendInput(1, new[] { MouseInput(ButtonFlag(b, down)) }, NativeMethods.INPUT.Size);
        }

        private static void Click(int b, int n)
        {
            if (b < 0 || b > 2) return;
            // `n` is the click count of this click (a double tap arrives as n:1 then n:2); inject exactly one
            // down/up and let Windows derive double-clicks from timing, never synthesise extra clicks.
            _ = n;
            var inputs = new[] { MouseInput(ButtonFlag(b, true)), MouseInput(ButtonFlag(b, false)) };
            NativeMethods.SendInput((uint)inputs.Length, inputs, NativeMethods.INPUT.Size);
        }

        private void Scroll(double dx, double dy, bool px)
        {
            if (px) WheelLines.Borrow();
            double perNotch = px ? Math.Max(1, _settings.TargetScrollPixelsPerNotch) : 1.0;
            // Protocol: +dy = content moves up (= Windows negative wheel); +dx = scroll right (= positive HWHEEL).
            _wheelRemY += -dy * 120.0 / perNotch;
            _wheelRemX += dx * 120.0 / perNotch;
            int iy = (int)Math.Truncate(_wheelRemY), ix = (int)Math.Truncate(_wheelRemX);
            _wheelRemY -= iy; _wheelRemX -= ix;
            var inputs = new List<NativeMethods.INPUT>(2);
            if (iy != 0) inputs.Add(MouseInput(NativeMethods.MOUSEEVENTF_WHEEL, iy));
            if (ix != 0) inputs.Add(MouseInput(NativeMethods.MOUSEEVENTF_HWHEEL, ix));
            if (inputs.Count > 0) NativeMethods.SendInput((uint)inputs.Count, inputs.ToArray(), NativeMethods.INPUT.Size);
        }

        // ---------------------------------------------------------------- keys

        private static readonly int[][] ModGroups =
        {
            new[] { KeyMap.HID_LSHIFT, KeyMap.HID_RSHIFT }, // bit 1
            new[] { KeyMap.HID_LCTRL, KeyMap.HID_RCTRL },   // bit 2
            new[] { KeyMap.HID_LALT, KeyMap.HID_RALT },     // bit 4
            new[] { KeyMap.HID_LGUI, KeyMap.HID_RGUI },     // bit 8
        };

        private bool SwapForPeer(string peer) =>
            _settings.SwapCmdCtrlForMac && PeerDirectory.Find(peer)?.Platform == "macos";

        private static int SwapHid(int hid) => hid switch
        {
            KeyMap.HID_LGUI => KeyMap.HID_LCTRL,
            KeyMap.HID_LCTRL => KeyMap.HID_LGUI,
            KeyMap.HID_RGUI => KeyMap.HID_RCTRL,
            KeyMap.HID_RCTRL => KeyMap.HID_RGUI,
            _ => hid,
        };

        private void Key(string peer, JsonObject m)
        {
            int hid = (int)(Msg.Num(m, "hid") ?? 0);
            bool down = Msg.Bool(m, "down") ?? true;
            string? text = Msg.Str(m, "text");
            int? mods = Msg.Num(m, "mods") is double md ? (int)md : null;
            bool swap = SwapForPeer(peer);
            if (swap)
            {
                hid = SwapHid(hid);
                if (mods is int mv) mods = (mv & ~(2 | 8)) | ((mv & 2) != 0 ? 8 : 0) | ((mv & 8) != 0 ? 2 : 0);
            }

            var h = HeldFor(peer);
            var map = KeyMap.FromHid(hid);
            bool known = map.scan != 0 || map.vk != 0;
            if (down)
            {
                if (known)
                {
                    InjectKey(hid, up: false);
                    h.Keys.Add(hid);
                }
                else if (!string.IsNullOrEmpty(text))
                {
                    InjectText(text);
                }
            }
            else if (h.Keys.Remove(hid))
            {
                InjectKey(hid, up: true);
            }

            // Self-heal lost modifier ups: release (never press) modifiers the controller says are not held.
            if (mods is int mm)
            {
                for (int g = 0; g < ModGroups.Length; g++)
                {
                    if ((mm & (1 << g)) != 0) continue;
                    foreach (int mh in ModGroups[g])
                        if (mh != hid && h.Keys.Remove(mh)) InjectKey(mh, up: true);
                }
            }
        }

        private static void InjectKey(int hid, bool up)
        {
            var (scan, ext, vk) = KeyMap.FromHid(hid);
            var i = new NativeMethods.INPUT { type = NativeMethods.INPUT_KEYBOARD };
            uint flags = (ext ? NativeMethods.KEYEVENTF_EXTENDEDKEY : 0) | (up ? NativeMethods.KEYEVENTF_KEYUP : 0);
            if (vk != 0)
                i.U.ki = new NativeMethods.KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = flags };
            else if (scan != 0)
                i.U.ki = new NativeMethods.KEYBDINPUT { wScan = scan, dwFlags = flags | NativeMethods.KEYEVENTF_SCANCODE };
            else return;
            NativeMethods.SendInput(1, new[] { i }, NativeMethods.INPUT.Size);
        }

        private static void InjectText(string text)
        {
            var inputs = new List<NativeMethods.INPUT>(text.Length * 2);
            foreach (char c in text)
            {
                var d = new NativeMethods.INPUT { type = NativeMethods.INPUT_KEYBOARD };
                d.U.ki = new NativeMethods.KEYBDINPUT { wScan = c, dwFlags = NativeMethods.KEYEVENTF_UNICODE };
                var u = d;
                u.U.ki.dwFlags |= NativeMethods.KEYEVENTF_KEYUP;
                inputs.Add(d); inputs.Add(u);
            }
            if (inputs.Count > 0) NativeMethods.SendInput((uint)inputs.Count, inputs.ToArray(), NativeMethods.INPUT.Size);
        }

        private void Release(string peer)
        {
            if (!_held.Remove(peer, out var h)) return;
            for (int b = 0; b < 3; b++)
                if (h.Buttons[b]) NativeMethods.SendInput(1, new[] { MouseInput(ButtonFlag(b, false)) }, NativeMethods.INPUT.Size);
            // Non-modifiers first, then modifiers, so nothing types a shifted character on the way out.
            foreach (int hid in h.Keys.OrderBy(k => KeyMap.IsModifierHid(k) ? 1 : 0)) InjectKey(hid, up: true);
        }

        private void ReleaseAllPeers()
        {
            EndLease();
            foreach (var id in _held.Keys.ToList()) Release(id);
        }

        // ---------------------------------------------------------------- actions

        private static void Combo(params int[] vks)
        {
            var inputs = new List<NativeMethods.INPUT>(vks.Length * 2);
            foreach (int vk in vks) inputs.Add(VkInput(vk, false));
            for (int i = vks.Length - 1; i >= 0; i--) inputs.Add(VkInput(vks[i], true));
            NativeMethods.SendInput((uint)inputs.Count, inputs.ToArray(), NativeMethods.INPUT.Size);
        }

        private static NativeMethods.INPUT VkInput(int vk, bool up)
        {
            var i = new NativeMethods.INPUT { type = NativeMethods.INPUT_KEYBOARD };
            i.U.ki = new NativeMethods.KEYBDINPUT
            {
                wVk = (ushort)vk,
                wScan = (ushort)NativeMethods.MapVirtualKey((uint)vk, 0),
                dwFlags = (KeyMap.IsExtendedVk(vk) ? NativeMethods.KEYEVENTF_EXTENDEDKEY : 0) | (up ? NativeMethods.KEYEVENTF_KEYUP : 0),
            };
            return i;
        }

        private static void DoAction(string? name)
        {
            switch (name)
            {
                case "lock": NativeMethods.LockWorkStation(); break;
                case "spotlight": Combo(KeyMap.VK_LWIN, KeyMap.VK_S); break;
                case "mission_control":
                case "recents": Combo(KeyMap.VK_LWIN, KeyMap.VK_TAB); break;
                case "app_expose": Combo(KeyMap.VK_LCONTROL, KeyMap.VK_LMENU, KeyMap.VK_TAB); break; // sticky Alt+Tab switcher
                case "last_app": Combo(KeyMap.VK_LMENU, KeyMap.VK_TAB); break;
                case "desktop_left": Combo(KeyMap.VK_LCONTROL, KeyMap.VK_LWIN, KeyMap.VK_LEFT); break;
                case "desktop_right": Combo(KeyMap.VK_LCONTROL, KeyMap.VK_LWIN, KeyMap.VK_RIGHT); break;
                case "home":
                case "show_desktop": Combo(KeyMap.VK_LWIN, KeyMap.VK_D); break;
                case "screenshot": Combo(KeyMap.VK_LWIN, KeyMap.VK_LSHIFT, KeyMap.VK_S); break; // Snipping Tool
                case "app_drawer": Combo(KeyMap.VK_LWIN); break;
                case "notifications": Combo(KeyMap.VK_LWIN, KeyMap.VK_N); break;
                case "quick_settings": Combo(KeyMap.VK_LWIN, KeyMap.VK_A); break;
                case "back": Combo(KeyMap.VK_BROWSER_BACK); break;
                case "vol_up": Combo(KeyMap.VK_VOLUME_UP); break;
                case "vol_down": Combo(KeyMap.VK_VOLUME_DOWN); break;
                case "vol_mute": Combo(KeyMap.VK_VOLUME_MUTE); break;
                case "media_play_pause": Combo(KeyMap.VK_MEDIA_PLAY_PAUSE); break;
                case "media_next": Combo(KeyMap.VK_MEDIA_NEXT_TRACK); break;
                case "media_prev": Combo(KeyMap.VK_MEDIA_PREV_TRACK); break;
                case "zoom_in": Combo(KeyMap.VK_LCONTROL, 0xBB); break;   // Ctrl+'=' (VK_OEM_PLUS), browsers' zoom in
                case "zoom_out": Combo(KeyMap.VK_LCONTROL, 0xBD); break;  // Ctrl+'-' (VK_OEM_MINUS)
                case "copy": Combo(KeyMap.VK_LCONTROL, KeyMap.VK_C); break;
                case "paste": Combo(KeyMap.VK_LCONTROL, KeyMap.VK_V); break;
                case "keyboard_toggle": Task.Run(TouchKeyboard.Toggle); break;
                default:
                    // brightness_*, assistant, dnd_toggle, swipe_*: no reliable Windows equivalent → ignored (§8.5).
                    Debug.WriteLine($"action ignored: {name}");
                    break;
            }
        }

        private static void Send(string peer, JsonObject msg)
        {
            try { PeerBus.Send(peer, msg); } catch (Exception ex) { Debug.WriteLine($"PeerBus.Send: {ex.Message}"); }
        }
    }

    /// <summary>Shows/hides the touch keyboard (TabTip) via its COM toggle; falls back to osk.exe.</summary>
    internal static class TouchKeyboard
    {
        [ComImport, Guid("37c994e7-432b-4834-a2f7-dce1f13b834b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        private interface ITipInvocation
        {
            void Toggle(IntPtr hwnd);
        }

        private static readonly Guid UIHostNoLaunch = new("4ce576fa-83dc-4f88-951c-9d0782b4e376");

        [DllImport("user32.dll")]
        private static extern IntPtr GetDesktopWindow();

        private static bool TryToggle()
        {
            try
            {
                var type = Type.GetTypeFromCLSID(UIHostNoLaunch);
                if (type == null) return false;
                object? o = Activator.CreateInstance(type);
                if (o is not ITipInvocation tip) return false;
                tip.Toggle(GetDesktopWindow());
                Marshal.ReleaseComObject(o);
                return true;
            }
            catch { return false; }
        }

        public static void Toggle()
        {
            if (TryToggle()) return;
            try
            {
                string tabTip = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonProgramFiles),
                    "microsoft shared", "ink", "TabTip.exe");
                if (File.Exists(tabTip))
                {
                    Process.Start(new ProcessStartInfo(tabTip) { UseShellExecute = true });
                    Thread.Sleep(600);
                    if (TryToggle()) return;
                }
            }
            catch { }
            try { Process.Start(new ProcessStartInfo("osk.exe") { UseShellExecute = true }); }
            catch (Exception ex) { Debug.WriteLine($"keyboard_toggle failed: {ex.Message}"); }
        }
    }
}
