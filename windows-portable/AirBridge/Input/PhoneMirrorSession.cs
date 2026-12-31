using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Text.Json.Nodes;
using System.Threading;

namespace AirBridge.Input
{
    /// <summary>A hardware H.264/HEVC decoder for the phone mirror. Frames come back through <see cref="FrameReady"/>
    /// as BGRA pixels (width, height, stride, buffer) on the decoder's thread.</summary>
    public interface IMirrorVideoDecoder : IDisposable
    {
        /// <summary>Decode one Annex-B access unit. Returns false when it needs a keyframe (start, loss, error).</summary>
        bool Decode(ReadOnlySpan<byte> annexB, ulong ptsUs, bool keyframe);
        event Action<int, int, int, byte[]>? FrameReady;
    }

    /// <summary>
    /// Phone-as-source mirroring on Windows (§8.7, PC as mirror_sink): asks the phone for its screen, feeds the
    /// 0x03 frames to the decoder and acks them. One per open window. Network callbacks on any thread.
    /// </summary>
    public sealed class PhoneMirrorSession
    {
        public string Peer { get; }
        private readonly object _lock = new();
        private PhoneMirrorState _state = new();
        private readonly MirrorAckPolicy _acks = new();
        private IMirrorVideoDecoder? _decoder;
        private bool _active;
        private long _lastKeyReq;

        /// <summary>Raised (on any thread) whenever the state changes.</summary>
        public event Action<PhoneMirrorState>? StateChanged;
        /// <summary>Decoded BGRA frame: width, height, stride, pixels (decoder thread).</summary>
        public event Action<int, int, int, byte[]>? Frame;

        public PhoneMirrorSession(string peer) { Peer = peer; }

        /// <summary>Pro mirroring (8.9), set by the app: start it for this session (true = it took over; the action asks
        /// for normal mirroring if adb can't reach the phone), whether it runs for a peer, and stopping it.</summary>
        public static Func<PhoneMirrorSession, Action, bool>? ProStart;
        public static Func<string, bool>? ProActive;
        public static Action<string>? ProStop;
        public static Action<string>? ProKey;

        public PhoneMirrorState State { get { lock (_lock) return _state; } }

        private int _wantW = 1280, _wantH = 1280;
        /// <summary>The refresh rate of the display the window is on (0 = unknown), for Auto frame rate (MirrorQuality).</summary>
        public int DisplayHz { get; set; }
        /// <summary>The chosen resolution and frame rate (0 = Auto), set by the window from the settings.</summary>
        public string Resolution { get; set; } = "auto";
        public int ChosenFps { get; set; }

        /// <summary>Another resolution or frame rate was chosen: ask again (no new prompt on a phone), or start Pro mirroring again.</summary>
        public void QualityChanged()
        {
            lock (_lock) { if (!_active) return; }
            if (ProActive?.Invoke(Peer) == true) { ProStop?.Invoke(Peer); if (ProStart?.Invoke(this, SendStart) != true) SendStart(); }
            else SendStart();
        }

        /// <summary>The picture's real pixels on this PC. A bigger one would only be shrunk again here, blurred and decoded for
        /// nothing: a small old PC fell behind on it and the source cut the quality until the picture broke into squares.</summary>
        public void Want(int w, int h)
        {
            w = Math.Clamp(w, 320, 3840) & ~1; h = Math.Clamp(h, 240, 3840) & ~1;
            lock (_lock)
            {
                if (Math.Abs(w - _wantW) < 8 && Math.Abs(h - _wantH) < 8) return;
                _wantW = w; _wantH = h;
                if (!_active || _state.Phase != PhoneMirrorPhase.Streaming) return;
            }
            if (ProActive?.Invoke(Peer) != true) SendStart();
        }

        private string? _wantDisplay;

        /// <summary>Shows another of the computer's displays, and stays on it when the window is resized or started again.</summary>
        public void ShowDisplay(string id)
        {
            lock (_lock)
            {
                if (!_active || (_wantDisplay ?? _state.DisplayId) == id) return; // shown, or on its way
                _wantDisplay = id;
            }
            SendStart();
        }

        public void Start()
        {
            lock (_lock)
            {
                _active = true;
                _acks.Reset();
                DisposeDecoder();
                var p = PeerDirectory.Find(Peer);
                Set(new PhoneMirrorState { Control = p?.Caps.Contains("ctl_target") == true, Typing = p?.Caps.Contains("type_target") == true });
            }
            if (ProStart?.Invoke(this, SendStart) == true) return;
            SendStart();
        }

        private void SendStart()
        {
            int w, h;
            string? display;
            // Without the display the source picks the one its pointer is on, which another window size must not change.
            lock (_lock) { w = _wantW; h = _wantH; display = _wantDisplay ?? _state.DisplayId; }
            (w, h) = MirrorQuality.Fit(w, h, Resolution);
            int fps = MirrorQuality.Fps(ChosenFps, DisplayHz);
            var start = new JsonObject
            {
                ["t"] = "mirror_start",
                ["codecs"] = new JsonArray("h264", "hevc"),
                ["maxW"] = w, ["maxH"] = h, ["fps"] = fps, ["bitrate"] = MirrorQuality.Bitrate(w, h, fps), ["ackEvery"] = MirrorAckPolicy.Every,
            };
            if (display != null) start["displayId"] = display;
            PeerBus.Send(Peer, start);
        }

        public void Stop()
        {
            lock (_lock)
            {
                if (!_active) return;
                _active = false;
                DisposeDecoder();
            }
            if (ProActive?.Invoke(Peer) == true) ProStop?.Invoke(Peer);
            else PeerBus.Send(Peer, Msg.Of("mirror_stop"));
        }

        public void PeerGone()
        {
            lock (_lock)
            {
                if (!_active) return;
                _active = false;
                DisposeDecoder();
                Set(_state with { Phase = PhoneMirrorPhase.Stopped, StopText = Words.T("The phone disconnected") });
            }
        }

        public void Handle(JsonObject m)
        {
            bool needStop = false;
            lock (_lock)
            {
                string? t = Msg.Str(m, "t");
                if (!_active && t != "error") return;
                var next = PhoneMirrorReducer.Apply(_state, m);
                if (t == "mirror_stop") { _active = false; DisposeDecoder(); }
                if (t == "mirror_info" && next.Phase == PhoneMirrorPhase.Streaming)
                {
                    if (next.Displays.All(d => d.Id != _wantDisplay)) _wantDisplay = null; // unplugged: the source chose another
                    if (_decoder == null || next.Codec != _state.Codec)
                    {
                        DisposeDecoder();
                        _decoder = MirrorDecoders.Create(next.Codec);
                        if (_decoder != null) _decoder.FrameReady += OnDecoded;
                    }
                    if (_decoder == null)
                    {
                        next = next with { Phase = PhoneMirrorPhase.Stopped, StopText = Words.T("Showing a phone's screen isn't available on this PC yet") };
                        _active = false;
                        needStop = true;
                    }
                }
                Set(next);
            }
            if (needStop) PeerBus.Send(Peer, Msg.Of("mirror_stop"));
            else if (Msg.Str(m, "t") == "mirror_info") RequestKeyframe(force: true);
        }

        public void OnFrame(ReadOnlyMemory<byte> frame) => OnFrame(frame, pro: false);

        /// <summary>A video frame; <paramref name="pro"/> = from Pro mirroring (nothing to ack to the phone app).</summary>
        public void OnFrame(ReadOnlyMemory<byte> frame, bool pro)
        {
            if (!MirrorFrame.TryParse(frame.Span, out ulong pts, out bool key, out _)) return;
            lock (_lock) { if (!_active) return; }
            // Decoded on a thread of its own: this one brings everything else from the device as well, the pointer included.
            var copy = frame.ToArray();
            int waiting;
            lock (_queue) { _queue.Enqueue((copy, pts, key, pro)); waiting = _queue.Count; Monitor.Pulse(_queue); }
            if (_worker == null) StartWorker();
            if (waiting > 45) // hopelessly behind: go on from the next whole picture
            {
                lock (_queue) _queue.Clear();
                RequestKeyframe(force: false);
            }
        }

        private readonly Queue<(byte[] Data, ulong Pts, bool Key, bool Pro)> _queue = new();
        private Thread? _worker;

        private void StartWorker()
        {
            lock (_queue)
            {
                if (_worker != null) return;
                _worker = new Thread(Work) { IsBackground = true, Name = "mirror decode" };
                _worker.Start();
            }
        }

        private void Work()
        {
            int n = 0, most = 0; double busy = 0; long since = Environment.TickCount64, bytes = 0;
            while (true)
            {
                (byte[] Data, ulong Pts, bool Key, bool Pro) f;
                lock (_queue)
                {
                    while (_queue.Count == 0)
                        if (!Monitor.Wait(_queue, 5000) && _queue.Count == 0) { _worker = null; return; } // the window closed or nothing comes
                    most = Math.Max(most, _queue.Count);
                    f = _queue.Dequeue();
                }
                IMirrorVideoDecoder? dec;
                bool ack;
                lock (_lock)
                {
                    if (!_active) continue;
                    dec = _decoder;
                    ack = _acks.OnFrame(Environment.TickCount64);
                }
                long t = Stopwatch.GetTimestamp();
                bool ok = dec == null;
                if (dec != null)
                    try { ok = dec.Decode(f.Data.AsSpan(10), f.Pts, f.Key); }
                    catch (Exception ex) { Debug.WriteLine($"mirror decode: {ex.Message}"); ok = false; }
                busy += Stopwatch.GetElapsedTime(t).TotalMilliseconds; n++; bytes += f.Data.Length;
                // §8.7: told once it is done, so the source goes as fast as this PC can show it and no faster.
                if (ack && !f.Pro) PeerBus.Send(Peer, new JsonObject { ["t"] = "mirror_ack", ["pts"] = (long)f.Pts });
                if (!ok) RequestKeyframe(force: false);
                long now = Environment.TickCount64;
                if (now - since >= 10_000)
                {
                    AirBridge.Net.Log.Info($"mirror: showing {_shownW}x{_shownH}, {n * 1000.0 / (now - since):0} pictures a second, {busy / n:0.0} ms each, {bytes * 8 / (now - since)} kbit/s, up to {most} waiting");
                    n = 0; busy = 0; bytes = 0; most = 0; since = now;
                }
            }
        }

        private int _shownW, _shownH;

        public void RequestKeyframe(bool force)
        {
            long now = Environment.TickCount64;
            lock (_lock)
            {
                if (!_active || (!force && now - _lastKeyReq < 500)) return;
                _lastKeyReq = now;
            }
            if (ProActive?.Invoke(Peer) == true) ProKey?.Invoke(Peer);
            else PeerBus.Send(Peer, Msg.Of("mirror_key"));
        }

        private void OnDecoded(int w, int h, int stride, byte[] px)
        {
            _shownW = w; _shownH = h;
            bool first;
            lock (_lock)
            {
                first = !_state.HasPicture;
                if (first) Set(_state with { HasPicture = true });
            }
            Frame?.Invoke(w, h, stride, px);
        }

        private void DisposeDecoder()
        {
            var d = _decoder;
            _decoder = null;
            if (d == null) return;
            d.FrameReady -= OnDecoded;
            try { d.Dispose(); } catch { }
        }

        // Under _lock.
        private void Set(PhoneMirrorState next)
        {
            if (ReferenceEquals(next, _state) || next == _state) return;
            _state = next;
            try { StateChanged?.Invoke(next); } catch (Exception ex) { Debug.WriteLine($"mirror state handler: {ex}"); }
        }
    }

    /// <summary>Routes phone-mirror traffic to the open sessions.</summary>
    public static class PhoneMirrorHub
    {
        private static readonly object Gate = new();
        private static readonly Dictionary<string, PhoneMirrorSession> Sessions = new();

        /// <summary>True when this PC can show a phone's screen (a decoder exists).</summary>
        public static bool Available => MirrorDecoders.Available;

        public static bool CanMirror(PeerInfo p) => Available && (p.Platform is "android" or "ios") && p.Caps.Contains("mirror_source");

        /// <summary>A Mac or another PC that shares its screen (#18): shown and controlled in the same window, without the
        /// phone's Back / Home / Recents.</summary>
        public static bool IsComputer(PeerInfo p) => p.Platform is "macos" or "windows" or "linux";
        public static bool CanShowScreen(PeerInfo p) => Available && IsComputer(p) && p.Caps.Contains("mirror_source");

        public static void Register(PhoneMirrorSession s) { lock (Gate) Sessions[s.Peer] = s; }
        public static void Unregister(PhoneMirrorSession s) { lock (Gate) if (Sessions.TryGetValue(s.Peer, out var cur) && cur == s) Sessions.Remove(s.Peer); }
        private static PhoneMirrorSession? Get(string peer) { lock (Gate) return Sessions.TryGetValue(peer, out var s) ? s : null; }

        public static bool IsMirroring(string peer) => Get(peer) != null;
        public static void Handle(string peer, JsonObject m) => Get(peer)?.Handle(m);
        public static void Frame(string peer, ReadOnlyMemory<byte> f) => Get(peer)?.OnFrame(f);

        public static void PeersChanged(IReadOnlyList<PeerInfo> peers)
        {
            var ready = new HashSet<string>();
            foreach (var p in peers) ready.Add(p.Id);
            List<PhoneMirrorSession> gone;
            lock (Gate) gone = Sessions.Values.Where(s => !ready.Contains(s.Peer)).ToList();
            foreach (var s in gone) s.PeerGone();
        }
    }
}
