using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Threading;
using Vortice.MediaFoundation;

namespace AirBridge.Input
{
    /// <summary>
    /// Decoder factory: the Media Foundation H.264 decoder (Input/WindowsMirrorDecode.cs). <see cref="Available"/> runs
    /// <c>AirBridge.exe --decode-selftest</c> once, in a child process: only when this PC really decoded a test picture
    /// does it advertise mirror_sink and offer to show a phone's or a computer's screen.
    /// </summary>
    public static class MirrorDecoders
    {
        private static readonly object Gate = new();
        private static bool? _available;

        public static bool Available
        {
            get
            {
                lock (Gate)
                {
                    if (_available is bool known) return known;
                    _available = SelfTest();
                    return _available.Value;
                }
            }
        }

        public static IMirrorVideoDecoder? Create(string codec)
        {
            if (codec != "h264" || !Available) return null;
            var d = MfH264Decoder.Create(out var err);
            if (d == null) AirBridge.Net.Log.Warn("mirror: " + err);
            return d;
        }

        private static bool SelfTest()
        {
            if (!OperatingSystem.IsWindows() || Environment.OSVersion.Version.Build < 17763) return false;
            string? exe = Environment.ProcessPath;
            if (string.IsNullOrEmpty(exe)) return false;
            try
            {
                var psi = new ProcessStartInfo(exe, "--decode-selftest") { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true };
                using var p = Process.Start(psi);
                if (p == null) return false;
                var read = System.Threading.Tasks.Task.Run(() => p.StandardOutput.ReadToEnd());
                if (!p.WaitForExit(8000)) { try { p.Kill(true); } catch { } AirBridge.Net.Log.Warn("mirror: decode self-test did not finish"); return false; }
                string said = read.Wait(1000) ? read.Result.Trim() : "";
                if (p.ExitCode != 0) { AirBridge.Net.Log.Info("mirror: can't show other screens (" + said + ")"); return false; }
                AirBridge.Net.Log.Info("mirror: decode self-test passed (" + said + ")");
                var start = Vortice.MediaFoundation.MediaFactory.MFStartup(false);
                return !start.Failure;
            }
            catch (Exception ex) { AirBridge.Net.Log.Warn("mirror: decode self-test could not run: " + ex.Message); return false; }
        }
    }

    /// <summary>
    /// The receiving half of a screen mirror on Windows (docs/protocol.md 8.7, issue #18): the Media Foundation H.264
    /// decoder, NV12 out, turned into BGRA for the mirror window. Lets this PC show a phone's or a Mac's screen.
    /// Like the encoder, this needs Windows, so the only proof it works is the self-test (<c>--decode-selftest</c>), which
    /// encodes one grab of the real screen and decodes it again; without a pass the PC doesn't advertise mirror_sink.
    /// </summary>
    internal sealed class MfH264Decoder : IMirrorVideoDecoder
    {
        private const int NeedMoreInput = unchecked((int)0xC00D6D72), StreamChange = unchecked((int)0xC00D6D61);
        private const int ProvidesSamples = 0x100;
        private static readonly Guid LowLatency = new("9c27891a-ed7a-40e1-88e8-b22727a024ee"); // MF_LOW_LATENCY, CODECAPI_AVLowLatencyMode

        private readonly IMFTransform _mft;
        private readonly object _gate = new();
        private bool _providesSamples;
        private int _outSize;
        private int _w, _h, _stride;
        /// <summary>The picture itself. Video is stored in blocks of 16, so the rest of _w x _h is filling, which shows as green.</summary>
        private int _seenW, _seenH;
        private static readonly Guid DisplayAperture = new("d7388766-18fe-48c6-a177-ee894867c8c4"); // MF_MT_MINIMUM_DISPLAY_APERTURE
        private bool _gotKey, _disposed;
        private bool _bt709;
        private static readonly Guid YuvMatrix = new("3e23d450-2c75-4d25-a00e-b91670d12327"); // MF_MT_YUV_MATRIX
        public event Action<int, int, int, byte[]>? FrameReady;

        private MfH264Decoder(IMFTransform mft) { _mft = mft; }

        public static MfH264Decoder? Create(out string? error)
        {
            error = null;
            try
            {
                using var found = MediaFactory.MFTEnumEx(TransformCategoryGuids.VideoDecoder,
                    (uint)(EnumFlag.EnumFlagSyncmft | EnumFlag.EnumFlagLocalmft | EnumFlag.EnumFlagSortandfilter),
                    new RegisterTypeInfo { GuidMajorType = MediaTypeGuids.Video, GuidSubtype = VideoFormatGuids.H264 }, null);
                var activate = found.FirstOrDefault();
                if (activate == null) { error = "no H.264 decoder on this PC"; return null; }
                var mft = activate.ActivateObject<IMFTransform>();
                // Every picture as soon as it is in. Without this the decoder keeps the first ones back to put them in order,
                // how many depends on the Windows version: a delay in the window, and on some PCs no picture in the self-test.
                try { mft.Attributes.Set(LowLatency, 1u); } catch (Exception ex) { AirBridge.Net.Log.Info("mirror: decoder without low latency: " + ex.Message); }
                using (var i = MediaFactory.MFCreateMediaType())
                {
                    i.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video);
                    i.Set(MediaTypeAttributeKeys.Subtype, VideoFormatGuids.H264);
                    i.Set(MediaTypeAttributeKeys.InterlaceMode, 2u); // progressive
                    mft.SetInputType(0, i, 0);
                }
                var d = new MfH264Decoder(mft);
                if (!d.PickNv12()) { error = "the decoder offers no NV12 output"; mft.Dispose(); return null; }
                mft.ProcessMessage(TMessageType.MessageNotifyBeginStreaming, UIntPtr.Zero);
                mft.ProcessMessage(TMessageType.MessageNotifyStartOfStream, UIntPtr.Zero);
                return d;
            }
            catch (Exception ex) { error = "decoder setup failed: " + ex.Message; return null; }
        }

        /// <summary>Chooses NV12 among the decoder's outputs and reads the picture size from it.</summary>
        private bool PickNv12()
        {
            for (int i = 0; ; i++)
            {
                IMFMediaType t;
                try { t = _mft.GetOutputAvailableType(0, i); } catch { return false; }
                using (t)
                {
                    if (t.GetGUID(MediaTypeAttributeKeys.Subtype) != VideoFormatGuids.NV12) continue;
                    _mft.SetOutputType(0, t, 0);
                    ReadFormat(t);
                    return true;
                }
            }
        }

        /// <summary>The library keeps this call to itself.</summary>
        [UnsafeAccessor(UnsafeAccessorKind.Method, Name = "GetBlob")]
        private static extern unsafe SharpGen.Runtime.Result GetBlob(IMFAttributes of, Guid key, void* to, uint size, IntPtr read);

        private void ReadAperture(IMFMediaType t)
        {
            try
            {
                // MFVideoArea: the offset (two fixed-point numbers, 0 here), then width and height.
                var area = new int[4];
                unsafe { fixed (int* at = area) if (GetBlob(t, DisplayAperture, at, 16, IntPtr.Zero).Failure) return; }
                if (area[0] == 0 && area[1] == 0 && area[2] > 1 && area[3] > 1 && area[2] <= _w && area[3] <= _h) (_seenW, _seenH) = (area[2], area[3]);
            }
            catch { } // not said: all of it is picture
        }

        private void ReadFormat(IMFMediaType t)
        {
            try
            {
                MediaFactory.MFGetAttributeSize(t, MediaTypeAttributeKeys.FrameSize, out uint w, out uint h);
                _w = (int)w; _h = (int)h;
            }
            catch { _w = _h = 0; }
            (_seenW, _seenH) = (_w, _h);
            ReadAperture(t);
            try { _bt709 = t.GetUInt32(YuvMatrix) == 1; } catch { _bt709 = false; } // 1 = BT.709, 2 = BT.601; absent = not said
            _stride = _w;
            try { _stride = (int)t.GetUInt32(MediaTypeAttributeKeys.DefaultStride); } catch { }
            if (_stride < _w) _stride = _w;
            var info = _mft.GetOutputStreamInfo(0);
            _providesSamples = (info.Flags & ProvidesSamples) != 0;
            _outSize = Math.Max(info.Size, _stride * Math.Max(_h, 16) * 3 / 2);
        }

        public bool Decode(ReadOnlySpan<byte> annexB, ulong ptsUs, bool keyframe)
        {
            lock (_gate)
            {
                if (_disposed) return false;
                if (!_gotKey && !keyframe) return false; // nothing to build on until a keyframe
                if (keyframe) _gotKey = true;
                try
                {
                    using (var buf = MediaFactory.MFCreateMemoryBuffer(annexB.Length))
                    {
                        buf.Lock(out IntPtr ptr, out _, out _);
                        try { Marshal.Copy(annexB.ToArray(), 0, ptr, annexB.Length); } finally { buf.Unlock(); }
                        buf.CurrentLength = annexB.Length;
                        using var sample = MediaFactory.MFCreateSample();
                        sample.AddBuffer(buf);
                        sample.SampleTime = (long)ptsUs * 10;
                        _mft.ProcessInput(0, sample, 0);
                    }
                    Drain();
                    return true;
                }
                catch (Exception ex)
                {
                    AirBridge.Net.Log.Warn("mirror decode: " + ex.Message);
                    _gotKey = false; // start again from the next keyframe
                    try { _mft.ProcessMessage(TMessageType.MessageCommandFlush, UIntPtr.Zero); } catch { }
                    return false;
                }
            }
        }

        private void Drain()
        {
            while (!_disposed)
            {
                IMFSample? made = null;
                var odb = new OutputDataBuffer { StreamID = 0 };
                if (!_providesSamples)
                {
                    made = MediaFactory.MFCreateSample();
                    using var ob = MediaFactory.MFCreateMemoryBuffer(_outSize);
                    made.AddBuffer(ob);
                    odb.Sample = made;
                }
                try
                {
                    var res = _mft.ProcessOutput(ProcessOutputFlags.None, 1, ref odb, out _);
                    if (res.Code == NeedMoreInput) return;
                    if (res.Code == StreamChange) { if (!PickNv12()) throw new InvalidOperationException("no NV12 after a format change"); continue; }
                    if (res.Failure) throw new InvalidOperationException($"decoder error 0x{res.Code:X8}");
                    var sample = odb.Sample ?? made!;
                    Emit(sample);
                    // Only a sample Media Foundation made is ours to let go of here. Ours comes back in another wrapper around the
                    // same memory: letting go of both freed it twice, and a minute of mirroring ended in a crash.
                    if (_providesSamples) odb.Sample?.Dispose();
                }
                finally { made?.Dispose(); }
            }
        }

        private void Emit(IMFSample sample)
        {
            if (_w < 2 || _h < 2) return;
            using var buf = sample.ConvertToContiguousBuffer();
            buf.Lock(out IntPtr ptr, out _, out int len);
            try
            {
                int need = _stride * _h * 3 / 2;
                if (len < need) return;
                var nv12 = new byte[need];
                Marshal.Copy(ptr, nv12, 0, need);
                int outStride = _seenW * 4;
                var bgra = new byte[outStride * _seenH];
                Nv12ToBgra(nv12, _stride, _seenW, _seenH, bgra, outStride, _bt709, rows: _h);
                FrameReady?.Invoke(_seenW, _seenH, outStride, bgra);
            }
            finally { buf.Unlock(); }
        }

        /// <summary>Limited range, with the colour matrix the stream names (a Mac and most phones: BT.709; computers: BT.601).
        /// On all processor cores: this is most of the work of showing a picture.</summary>
        internal static void Nv12ToBgra(byte[] nv12, int stride, int w, int h, byte[] bgra, int outStride, bool bt709 = false, int rows = 0)
        {
            int rv = bt709 ? 459 : 409, gu = bt709 ? 55 : 100, gv = bt709 ? 136 : 208, bu = bt709 ? 541 : 516;
            int uvBase = stride * Math.Max(rows, h), pairs = (h + 1) / 2, bands = Math.Clamp(Environment.ProcessorCount, 1, 8);
            System.Threading.Tasks.Parallel.For(0, bands, band =>
            {
                ref byte src = ref MemoryMarshal.GetArrayDataReference(nv12);
                ref byte dst = ref MemoryMarshal.GetArrayDataReference(bgra);
                for (int pair = pairs * band / bands; pair < pairs * (band + 1) / bands; pair++)
                {
                    ref byte uv = ref Unsafe.Add(ref src, uvBase + pair * stride);
                    for (int y = pair * 2; y < Math.Min(h, pair * 2 + 2); y++)
                    {
                        ref byte line = ref Unsafe.Add(ref src, y * stride);
                        ref uint to = ref Unsafe.As<byte, uint>(ref Unsafe.Add(ref dst, y * outStride));
                        for (int x = 0; x < w; x += 2)
                        {
                            int d = Unsafe.Add(ref uv, x) - 128, e = Unsafe.Add(ref uv, x + 1) - 128;
                            int r = rv * e + 128, g = 128 - gu * d - gv * e, b = bu * d + 128;
                            for (int k = x; k < x + 2 && k < w; k++)
                            {
                                int c = 298 * (Unsafe.Add(ref line, k) - 16);
                                int rr = (c + r) >> 8, gg = (c + g) >> 8, bb = (c + b) >> 8;
                                if ((uint)rr > 255) rr = rr < 0 ? 0 : 255;
                                if ((uint)gg > 255) gg = gg < 0 ? 0 : 255;
                                if ((uint)bb > 255) bb = bb < 0 ? 0 : 255;
                                Unsafe.Add(ref to, k) = 0xFF000000u | (uint)rr << 16 | (uint)gg << 8 | (uint)bb;
                            }
                        }
                    }
                }
            });
        }

        public void Dispose()
        {
            lock (_gate)
            {
                if (_disposed) return;
                _disposed = true;
                try { _mft.ProcessMessage(TMessageType.MessageNotifyEndOfStream, UIntPtr.Zero); _mft.ProcessMessage(TMessageType.MessageCommandFlush, UIntPtr.Zero); } catch { }
                try { _mft.Dispose(); } catch { }
            }
        }
    }

    /// <summary>
    /// <c>AirBridge.exe --decode-selftest</c>, in a child process: grab the screen once, encode it with this PC's encoder,
    /// decode it with its decoder, and check a picture of the right size comes out. Exit code 0 means this PC can show
    /// another device's screen.
    /// </summary>
    public static class WindowsDecodeSelfTest
    {
        /// <param name="lots">1,500 pictures through one decoder instead of one (about a minute of a phone's screen), for finding
        /// what only goes wrong after a while.</param>
        public static int Run(bool lots = false)
        {
            try
            {
                DpiBootstrap.EnterThread();
                var start = MediaFactory.MFStartup(false);
                if (start.Failure) return Fail($"Media Foundation did not start (0x{start.Code:X8})");
                var platform = new WindowsMirrorPlatform();
                var disp = platform.PickDisplay(null);
                var (w, h) = MirrorSourceCore.Fit(disp.PixelW, disp.PixelH, 640, 360);
                var frames = new List<EncodedFrame>();
                using var enc = MfH264Encoder.Create(w, h, 30, 1_000_000, frames.Add, out var err);
                if (enc == null) return Fail(err ?? "no encoder to make a test picture");
                using var grab = new GdiGrabber(disp, w, h);
                for (int i = 0; i < 12 && !frames.Any(f => f.AnnexB.Length > 0); i++)
                {
                    var f = grab.Grab(force: true);
                    if (f == null) return Fail("the screen could not be captured");
                    try { enc.Encode(f, 33_333L * (i + 1)); } finally { f.Release(); }
                }
                var key = frames.FirstOrDefault(f => f.AnnexB.Length > 0 && f.Keyframe);
                if (key == null) return Fail("no test picture");
                using var dec = MfH264Decoder.Create(out var derr);
                if (dec == null) return Fail(derr ?? "no decoder");
                int gotW = 0, gotH = 0;
                dec.FrameReady += (fw, fh, _, _) => { gotW = fw; gotH = fh; };
                dec.Decode(key.AnnexB, (ulong)key.PtsUs, true);
                // Some decoders hold the first picture until more data comes: feed the rest, then the same keyframe again.
                foreach (var f in frames.Where(f => f.AnnexB.Length > 0 && !ReferenceEquals(f, key))) { if (gotW > 0) break; dec.Decode(f.AnnexB, (ulong)f.PtsUs, f.Keyframe); }
                for (int i = 0; i < 4 && gotW == 0; i++) dec.Decode(key.AnnexB, (ulong)(key.PtsUs + 33_333 * (i + 1)), true);
                if (gotW == 0) return Fail("the decoder produced no picture");
                if (Math.Abs(gotW - w) > 16 || Math.Abs(gotH - h) > 16) return Fail($"the decoded picture is {gotW}x{gotH}, expected {w}x{h}");
                if (lots)
                {
                    int shown = 0;
                    dec.FrameReady += (_, _, _, _) => shown++;
                    for (int i = 0; i < 1500; i++)
                    {
                        int from = frames.Count;
                        var f = grab.Grab(force: true);
                        if (f == null) continue;
                        try { enc.Encode(f, 33_333L * (i + 100)); } finally { f.Release(); }
                        for (int k = from; k < frames.Count; k++) if (frames[k].AnnexB.Length > 0) dec.Decode(frames[k].AnnexB, (ulong)frames[k].PtsUs, frames[k].Keyframe);
                        frames.RemoveRange(0, frames.Count);
                        if (i % 100 == 99) { GC.Collect(); GC.WaitForPendingFinalizers(); Console.WriteLine($"{i + 1} in, {shown} shown"); }
                    }
                    if (shown < 1000) return Fail($"only {shown} pictures of 1500");
                }
                Console.WriteLine($"ok {gotW}x{gotH}");
                return 0;
            }
            catch (Exception ex) { return Fail(ex.Message); }
        }

        private static int Fail(string why) { Console.WriteLine(why); return 1; }
    }
}
