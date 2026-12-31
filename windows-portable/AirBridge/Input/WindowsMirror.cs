using System;
using System.Buffers;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using Vortice.MediaFoundation;

namespace AirBridge.Input
{
    // The Windows half of the screen mirror (docs/protocol.md 8.7): a GDI screen grab and the Microsoft H.264 encoder from
    // Media Foundation. The protocol logic is MirrorSourceCore; the picture maths is VideoPixels and H264Stream (all of
    // those are checked on any OS). This file needs Windows, so the only proof it works is the self-test below, which
    // MirrorPlatformFactory runs on the real PC (in a separate process) before mirror_source is ever advertised.

    /// <summary>One captured picture as NV12, from a pool. Counted so the core can keep the last one for idle re-sends.</summary>
    internal sealed class Nv12Frame : ICapturedFrame
    {
        public byte[] Data { get; }
        public int Length { get; }
        private int _refs = 1;
        public Nv12Frame(int length) { Length = length; Data = ArrayPool<byte>.Shared.Rent(length); }
        public void Retain() => Interlocked.Increment(ref _refs);
        public void Release() { if (Interlocked.Decrement(ref _refs) == 0) ArrayPool<byte>.Shared.Return(Data); }
    }

    internal static class Gdi
    {
        public const int SRCCOPY = 0x00CC0020, HALFTONE = 4, DI_NORMAL = 3, CURSOR_SHOWING = 1;

        [StructLayout(LayoutKind.Sequential)]
        public struct BITMAPINFOHEADER
        {
            public uint biSize; public int biWidth, biHeight; public ushort biPlanes, biBitCount; public uint biCompression, biSizeImage;
            public int biXPelsPerMeter, biYPelsPerMeter; public uint biClrUsed, biClrImportant;
        }
        [StructLayout(LayoutKind.Sequential)] public struct BITMAPINFO { public BITMAPINFOHEADER bmiHeader; public uint bmiColors; }
        [StructLayout(LayoutKind.Sequential)] public struct POINT { public int x, y; }
        [StructLayout(LayoutKind.Sequential)] public struct CURSORINFO { public int cbSize, flags; public IntPtr hCursor; public POINT ptScreenPos; }
        [StructLayout(LayoutKind.Sequential)] public struct ICONINFO { public bool fIcon; public int xHotspot, yHotspot; public IntPtr hbmMask, hbmColor; }

        [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr hwnd);
        [DllImport("gdi32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr CreateDC(string driver, string device, string? output, IntPtr devmode);
        [DllImport("gdi32.dll")] public static extern int GetDeviceCaps(IntPtr hdc, int index);
        public const int VREFRESH = 116;
        [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hwnd, IntPtr hdc);
        [DllImport("user32.dll")] public static extern bool GetCursorInfo(ref CURSORINFO ci);
        [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
        [DllImport("user32.dll")] public static extern bool GetIconInfo(IntPtr hIcon, out ICONINFO info);
        [DllImport("user32.dll")] public static extern bool DrawIconEx(IntPtr hdc, int x, int y, IntPtr hIcon, int cx, int cy, int step, IntPtr brush, int flags);
        [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr hdc);
        [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr hdc);
        [DllImport("gdi32.dll")] public static extern IntPtr CreateDIBSection(IntPtr hdc, ref BITMAPINFO bmi, uint usage, out IntPtr bits, IntPtr section, uint offset);
        [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr hdc, IntPtr obj);
        [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr obj);
        [DllImport("gdi32.dll")] public static extern int SetStretchBltMode(IntPtr hdc, int mode);
        [DllImport("gdi32.dll")] public static extern bool SetBrushOrgEx(IntPtr hdc, int x, int y, IntPtr old);
        [DllImport("gdi32.dll")] public static extern bool StretchBlt(IntPtr dst, int x, int y, int w, int h, IntPtr src, int sx, int sy, int sw, int sh, int rop);
        [DllImport("gdi32.dll")] public static extern bool GdiFlush();
    }

    internal interface IScreenGrabber : IDisposable
    {
        /// <summary>The picture as NV12, or null when nothing changed since the last call. May wait up to <paramref name="waitMs"/> for a change.</summary>
        Nv12Frame? Grab(bool force, int waitMs);
        /// <summary>Failed grabs in a row.</summary>
        int Failures { get; }
    }

    /// <summary>Grabs one display with GDI, scaled to w x h, as NV12: works everywhere but is slow, so only where
    /// <see cref="DxgiGrabber"/> can not. Not thread safe: use it from one thread.</summary>
    internal sealed class GdiGrabber : IScreenGrabber
    {
        private readonly MirrorDisplay _d;
        private readonly int _w, _h, _stride;
        private readonly IntPtr _screen, _mem, _dib, _old, _bits;
        private readonly byte[] _bgra;
        private ulong _lastPrint;
        private bool _havePrint;
        private readonly ScreenCursor _cursor;
        public int Failures { get; private set; }

        public GdiGrabber(MirrorDisplay d, int w, int h, Action<string>? onCursorShape = null)
        {
            _cursor = new ScreenCursor(onCursorShape);
            _d = d; _w = w; _h = h; _stride = w * 4;
            _screen = Gdi.GetDC(IntPtr.Zero);
            if (_screen == IntPtr.Zero) throw new InvalidOperationException("no screen device context");
            _mem = Gdi.CreateCompatibleDC(_screen);
            var bmi = new Gdi.BITMAPINFO { bmiHeader = new Gdi.BITMAPINFOHEADER { biSize = (uint)Marshal.SizeOf<Gdi.BITMAPINFOHEADER>(), biWidth = w, biHeight = -h, biPlanes = 1, biBitCount = 32, biCompression = 0 } };
            _dib = Gdi.CreateDIBSection(_mem, ref bmi, 0, out _bits, IntPtr.Zero, 0);
            if (_dib == IntPtr.Zero || _bits == IntPtr.Zero) { Dispose(); throw new InvalidOperationException("cannot create a bitmap"); }
            _old = Gdi.SelectObject(_mem, _dib);
            Gdi.SetStretchBltMode(_mem, Gdi.HALFTONE);
            Gdi.SetBrushOrgEx(_mem, 0, 0, IntPtr.Zero);
            _bgra = new byte[_stride * h];
        }

        /// <summary>The picture as NV12, or null when the screen has not changed since the last call (the core re-sends the last picture while idle).</summary>
        public Nv12Frame? Grab(bool force, int waitMs = 0)
        {
            // No CAPTUREBLT: Windows hides the real cursor for each such copy, so it blinked while the screen was shown. The
            // desktop is composed, so see-through windows are in the picture without it.
            if (!Gdi.StretchBlt(_mem, 0, 0, _w, _h, _screen, _d.Left, _d.Top, _d.Width, _d.Height, Gdi.SRCCOPY)) { Failures++; return null; }
            Failures = 0;
            _cursor.Update();
            _cursor.Draw(_mem, _d.Left, _d.Top, (double)_w / Math.Max(1, _d.Width), (double)_h / Math.Max(1, _d.Height), _w, _h);
            Gdi.GdiFlush();
            Marshal.Copy(_bits, _bgra, 0, _bgra.Length);
            ulong print = VideoPixels.Fingerprint(_bgra, _stride, _w, _h);
            if (!force && _havePrint && print == _lastPrint) return null;
            _lastPrint = print; _havePrint = true;
            var f = new Nv12Frame(VideoPixels.Nv12Size(_w, _h));
            VideoPixels.BgraToNv12(_bgra, _stride, _w, _h, f.Data);
            return f;
        }

        public void Dispose()
        {
            if (_mem != IntPtr.Zero && _old != IntPtr.Zero) Gdi.SelectObject(_mem, _old);
            if (_dib != IntPtr.Zero) Gdi.DeleteObject(_dib);
            if (_mem != IntPtr.Zero) Gdi.DeleteDC(_mem);
            if (_screen != IntPtr.Zero) Gdi.ReleaseDC(IntPtr.Zero, _screen);
        }
    }

    /// <summary>The real pointer: drawn into the picture, or left out and its shape reported (§8.7 mirror_cursor).</summary>
    internal sealed class ScreenCursor
    {
        private readonly Action<string>? _report;
        private string _shape = "";
        private Gdi.CURSORINFO _now;
        private bool _showing;

        /// <summary><paramref name="report"/>: when set, the pointer is left out of the picture and its shape is reported on every change.</summary>
        public ScreenCursor(Action<string>? report) { _report = report; }

        /// <summary>True when the pointer belongs in the picture.</summary>
        public bool Drawn => _report == null && _showing;

        [DllImport("user32.dll")] private static extern IntPtr LoadCursor(IntPtr hInstance, IntPtr name);
        /// <summary>The system cursors (shared handles), by shape name.</summary>
        private static readonly (IntPtr Handle, string Shape)[] SystemCursors = new (int Id, string Shape)[]
        {
            (32513, "text"), (32649, "pointer"), (32514, "wait"), (32650, "progress"), (32515, "crosshair"), (32646, "move"),
            (32648, "not-allowed"), (32644, "ew-resize"), (32645, "ns-resize"), (32642, "nwse-resize"), (32643, "nesw-resize"),
        }.Select(c => (LoadCursor(IntPtr.Zero, (IntPtr)c.Id), c.Shape)).ToArray();

        /// <summary>The shape of a cursor handle: one of the system cursors, else an arrow.</summary>
        public static string ShapeOf(IntPtr hCursor)
        {
            foreach (var (h, s) in SystemCursors) if (h == hCursor) return s;
            return "arrow";
        }

        /// <summary>Reads the pointer. True when a drawn pointer moved, changed or went away, so the picture is out of date.</summary>
        public bool Update()
        {
            var was = _now; bool showed = _showing;
            _now = new Gdi.CURSORINFO { cbSize = Marshal.SizeOf<Gdi.CURSORINFO>() };
            _showing = Gdi.GetCursorInfo(ref _now) && (_now.flags & Gdi.CURSOR_SHOWING) != 0 && _now.hCursor != IntPtr.Zero;
            if (_report != null)
            {
                // The real cursor changed shape (a window edge, a text field, a link): the viewer shows it on its pointer.
                string shape = _showing ? ShapeOf(_now.hCursor) : "arrow";
                if (shape != _shape) { _shape = shape; _report(shape); }
                return false;
            }
            return _showing != showed || (_showing && (was.hCursor != _now.hCursor || was.ptScreenPos.x != _now.ptScreenPos.x || was.ptScreenPos.y != _now.ptScreenPos.y));
        }

        /// <summary>Draws the pointer on a picture of w x h whose top left is at (left, top) on the desktop.</summary>
        public void Draw(IntPtr dc, int left, int top, double sx, double sy, int w, int h)
        {
            if (!Drawn) return;
            int hx = 0, hy = 0;
            if (Gdi.GetIconInfo(_now.hCursor, out var ii))
            {
                hx = ii.xHotspot; hy = ii.yHotspot;
                if (ii.hbmMask != IntPtr.Zero) Gdi.DeleteObject(ii.hbmMask);
                if (ii.hbmColor != IntPtr.Zero) Gdi.DeleteObject(ii.hbmColor);
            }
            int x = (int)Math.Round((_now.ptScreenPos.x - left - hx) * sx), y = (int)Math.Round((_now.ptScreenPos.y - top - hy) * sy);
            if (x < -64 || y < -64 || x >= w || y >= h) return;
            Gdi.DrawIconEx(dc, x, y, _now.hCursor, 0, 0, 0, IntPtr.Zero, Gdi.DI_NORMAL);
        }
    }

    /// <summary>Whether the fast capture passed its test in a child process at start (<see cref="MirrorPlatformFactory"/>).</summary>
    internal static class FastCapture
    {
        public static volatile bool Allowed;
    }

    /// <summary>Delivers a picture whenever the screen changes, up to <c>fps</c> a second, until disposed.</summary>
    internal sealed class ScreenCapture : IMirrorCapture
    {
        private readonly MirrorDisplay _d;
        private readonly int _w, _h, _fps;
        private readonly Action<ICapturedFrame> _onFrame;
        private readonly Action<string> _onStopped;
        private readonly CaptureThread _thread = new();
        private readonly Action<string>? _onCursorShape;

        public ScreenCapture(MirrorDisplay d, int w, int h, int fps, Action<ICapturedFrame> onFrame, Action<string> onStopped, Action<string>? onCursorShape = null)
        { _d = d; _w = w; _h = h; _fps = Math.Max(1, fps); _onFrame = onFrame; _onStopped = onStopped; _onCursorShape = onCursorShape; }

        public void Start() => _thread.Start(Run);

        private void Run()
        {
            string? why = null;
            IScreenGrabber? g = null;
            try
            {
                DpiBootstrap.EnterThread(); // physical pixels, like the monitor list
                g = Open();
                var sw = Stopwatch.StartNew();
                long interval = Stopwatch.Frequency / _fps, next = 0, look = 0, opened = 0;
                int gone = 0;
                bool first = true, again = false;
                Nv12Frame? held = null; // a fast-capture picture that came before its turn: sent at its turn unless a newer one comes
                try
                {
                while (!_thread.Stopping)
                {
                    // The fast capture waits for the display's next picture itself, so it is paced by waiting there, never by
                    // sleeping: a sleep lasts at least 15 ms on Windows, which would hold 120 a second down to about 60.
                    bool paced = g is DxgiGrabber;
                    long left = next - sw.ElapsedTicks;
                    int waitMs = paced ? (int)Math.Clamp(left * 1000 / Stopwatch.Frequency, 1, Math.Max(1, 1000 / _fps)) : Math.Max(1, 1000 / _fps);
                    Nv12Frame? f;
                    try { f = g.Grab(force: first, waitMs: waitMs); }
                    catch (Exception ex) when (g is DxgiGrabber)
                    {
                        // The fast capture broke after it had started (the card's video processor, reading the picture back):
                        // the slower one takes over for the rest of this mirror instead of ending it.
                        g = Slower(g, "failed: " + ex.Message);
                        first = true; opened = sw.ElapsedTicks;
                        held?.Release(); held = null;
                        continue;
                    }
                    if (paced && !first)
                    {
                        // Up to half a turn early still counts, so a 144 Hz display gives 120 a second, not every other one (72).
                        if (f != null) { held?.Release(); held = f; f = null; }
                        if (held != null && sw.ElapsedTicks >= next - interval / 2)
                        {
                            again = false;
                            _onFrame(held); held = null;
                            next = Math.Max(next + interval, sw.ElapsedTicks - interval / 2); // late: no burst to catch up
                        }
                        else if (held == null && sw.ElapsedTicks >= next + interval) next = sw.ElapsedTicks; // nothing new: no catching up later
                    }
                    else if (f != null) { first = again = false; _onFrame(f); if (paced) next = sw.ElapsedTicks + interval; }
                    else if (first && g is DxgiGrabber && gone == 0 && sw.ElapsedTicks - opened > Stopwatch.Frequency * 3 / 2)
                    {
                        // Opened, but no picture after 1.5 s: some drivers duplicate a screen without ever handing over a frame.
                        g = Slower(g, "no picture");
                        opened = sw.ElapsedTicks;
                        continue;
                    }
                    if (sw.ElapsedTicks >= look)
                    {
                        // Turned, another resolution or moved: the size of the stream and the pointer's place on it are wrong now.
                        look = sw.ElapsedTicks + Stopwatch.Frequency / 2;
                        var now = WindowsMirrorPlatform.Find(_d.Id);
                        if (now is { } d && d != _d) { why = MirrorSourceCore.DisplayChanged; break; }
                        gone = now == null ? gone + 1 : 0; // a mode change takes it away for a moment
                        if (gone > 4) { why = "display gone"; break; }
                    }
                    if (g.Failures >= _fps && gone == 0)
                    {
                        // Many failures in a row: the graphics driver was reset, or the screen is not available (locked, secure desktop).
                        if (again)
                        {
                            // Opened again and still failing. The fast capture gives the slower one a turn before the mirror ends.
                            if (g is DxgiGrabber) { g = Slower(g, "keeps failing"); first = true; again = false; opened = sw.ElapsedTicks; held?.Release(); held = null; continue; }
                            why = "screen not available"; break;
                        }
                        again = first = true;
                        held?.Release(); held = null;
                        g.Dispose(); g = null;
                        g = Open();
                        opened = sw.ElapsedTicks;
                    }
                    if (g is DxgiGrabber) continue; // paced above
                    next += interval;
                    long wait = next - sw.ElapsedTicks;
                    if (wait > 0) Thread.Sleep((int)Math.Max(1, wait * 1000 / Stopwatch.Frequency)); else next = sw.ElapsedTicks;
                }
                }
                finally { held?.Release(); }
            }
            catch (Exception ex) { why = "capture error: " + ex.Message; }
            finally { g?.Dispose(); }
            if (!_thread.Stopping && why != null) _onStopped(why);
        }

        /// <summary>Set once the fast capture failed during this mirror: from then on only the slower one is opened.</summary>
        private bool _slow;

        private IScreenGrabber Open()
        {
            if (_slow || !FastCapture.Allowed) return new GdiGrabber(_d, _w, _h, _onCursorShape);
            try { return new DxgiGrabber(_d.Id, _w, _h, _onCursorShape); }
            catch (Exception ex)
            {
                AirBridge.Net.Log.Info("mirror: slower capture (" + ex.Message + ")");
                return new GdiGrabber(_d, _w, _h, _onCursorShape);
            }
        }

        /// <summary>Ends the fast capture and opens the slower one in its place, for the rest of this mirror.</summary>
        private IScreenGrabber Slower(IScreenGrabber fast, string why)
        {
            AirBridge.Net.Log.Warn("mirror: slower capture, the fast one " + why);
            try { fast.Dispose(); } catch { }
            _slow = true;
            return new GdiGrabber(_d, _w, _h, _onCursorShape);
        }

        public void Dispose() => _thread.Stop();
    }

    /// <summary>The encoder control interface (codecapi.h): force a keyframe, change the bitrate. Declared here because the library does not wrap it.</summary>
    [ComImport, Guid("901db4c7-31ce-41a2-85dc-8fa0bf41b8da"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    internal interface ICodecApi
    {
        [PreserveSig] int IsSupported(ref Guid api);
        [PreserveSig] int IsModifiable(ref Guid api);
        [PreserveSig] int GetParameterRange(ref Guid api, [MarshalAs(UnmanagedType.Struct)] out object min, [MarshalAs(UnmanagedType.Struct)] out object max, [MarshalAs(UnmanagedType.Struct)] out object step);
        [PreserveSig] int GetParameterValues(ref Guid api, out IntPtr values, out uint count);
        [PreserveSig] int GetDefaultValue(ref Guid api, [MarshalAs(UnmanagedType.Struct)] out object value);
        [PreserveSig] int GetValue(ref Guid api, [MarshalAs(UnmanagedType.Struct)] out object value);
        [PreserveSig] int SetValue(ref Guid api, [In, MarshalAs(UnmanagedType.Struct)] ref object value);
    }

    /// <summary>The Microsoft H.264 encoder (a Media Foundation transform): NV12 in, Annex-B out, low latency, no B-frames.</summary>
    internal sealed class MfH264Encoder : IMirrorEncoder
    {
        private static readonly Guid ApiLowLatency = new("9c27891a-ed7a-40e1-88e8-b22727a024ee");
        private static readonly Guid ApiRateControl = new("1c0608e9-370c-4710-8a58-cb6181c42423");
        private static readonly Guid ApiMeanBitrate = new("f7222374-2144-4815-b550-a37f8e12ee52");
        private static readonly Guid ApiGopSize = new("95f31b26-95a4-41aa-9303-246a7fc6eef1");
        private static readonly Guid ApiBFrames = new("8d390aac-dc5c-4200-b57f-814d04babab2");
        private static readonly Guid ApiForceKeyFrame = new("398c1b98-8353-475a-9ef2-8f265d260345");
        private const int NeedMoreInput = unchecked((int)0xC00D6D72), StreamChange = unchecked((int)0xC00D6D61);
        private const int ProvidesSamples = 0x100;

        public string Codec => "h264";
        private readonly IMFTransform _mft;
        private readonly Action<EncodedFrame> _output;
        private readonly int _w, _h, _fps;
        private readonly ICodecApi? _api;
        private readonly bool _providesSamples;
        private readonly int _outBufSize;
        private byte[]? _header;
        private bool _headerRead, _disposed;

        private MfH264Encoder(IMFTransform mft, int w, int h, int fps, Action<EncodedFrame> output)
        {
            _mft = mft; _w = w; _h = h; _fps = fps; _output = output;
            try { _api = Marshal.GetObjectForIUnknown(mft.NativePointer) as ICodecApi; } catch { _api = null; }
            var info = mft.GetOutputStreamInfo(0);
            _providesSamples = (info.Flags & ProvidesSamples) != 0;
            _outBufSize = Math.Max(1 << 20, info.Size);
        }

        /// <summary>Makes an encoder, or returns null with the reason in <paramref name="error"/>.</summary>
        public static MfH264Encoder? Create(int w, int h, int fps, int bitrate, Action<EncodedFrame> output, out string? error)
        {
            error = null;
            try
            {
                using var found = MediaFactory.MFTEnumEx(TransformCategoryGuids.VideoEncoder,
                    (uint)(EnumFlag.EnumFlagSyncmft | EnumFlag.EnumFlagLocalmft | EnumFlag.EnumFlagSortandfilter), null,
                    new RegisterTypeInfo { GuidMajorType = MediaTypeGuids.Video, GuidSubtype = VideoFormatGuids.H264 });
                var activate = found.FirstOrDefault();
                if (activate == null) { error = "no H.264 encoder on this PC"; return null; }
                IMFTransform mft = activate.ActivateObject<IMFTransform>();
                // Before anything else: once the formats are set the encoder still says yes to this, but goes on working on
                // 8 pictures at a time and gives each one out only when 8 more have come. On a quiet screen that was over a second.
                try { mft.Attributes.Set(ApiLowLatency, 1u); } catch { }
                try { if (Marshal.GetObjectForIUnknown(mft.NativePointer) is ICodecApi api) { Guid g = ApiLowLatency; object on = true; api.SetValue(ref g, ref on); } } catch { }

                using (var o = MediaFactory.MFCreateMediaType())
                {
                    o.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video);
                    o.Set(MediaTypeAttributeKeys.Subtype, VideoFormatGuids.H264);
                    o.Set(MediaTypeAttributeKeys.AvgBitrate, (uint)bitrate);
                    MediaFactory.MFSetAttributeSize(o, MediaTypeAttributeKeys.FrameSize, (uint)w, (uint)h);
                    MediaFactory.MFSetAttributeRatio(o, MediaTypeAttributeKeys.FrameRate, (uint)fps, 1);
                    MediaFactory.MFSetAttributeRatio(o, MediaTypeAttributeKeys.PixelAspectRatio, 1, 1);
                    o.Set(MediaTypeAttributeKeys.InterlaceMode, 2u);   // progressive
                    o.Set(MediaTypeAttributeKeys.Mpeg2Profile, 66u);   // Baseline: no B-frames, decodes everywhere
                    mft.SetOutputType(0, o, 0);
                }
                using (var i = MediaFactory.MFCreateMediaType())
                {
                    i.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video);
                    i.Set(MediaTypeAttributeKeys.Subtype, VideoFormatGuids.NV12);
                    MediaFactory.MFSetAttributeSize(i, MediaTypeAttributeKeys.FrameSize, (uint)w, (uint)h);
                    MediaFactory.MFSetAttributeRatio(i, MediaTypeAttributeKeys.FrameRate, (uint)fps, 1);
                    MediaFactory.MFSetAttributeRatio(i, MediaTypeAttributeKeys.PixelAspectRatio, 1, 1);
                    i.Set(MediaTypeAttributeKeys.InterlaceMode, 2u);
                    mft.SetInputType(0, i, 0);
                }
                var enc = new MfH264Encoder(mft, w, h, fps, output);
                // Constant bitrate, a keyframe at least every 2 s, no B-frames. Each is optional: if one is refused
                // the encoder still works, just with the encoder's own default for it.
                enc.Set(ApiRateControl, 0u);                    // CBR
                enc.Set(ApiMeanBitrate, (uint)bitrate);
                enc.Set(ApiGopSize, (uint)(fps * 2));
                enc.Set(ApiBFrames, 0u);
                mft.ProcessMessage(TMessageType.MessageNotifyBeginStreaming, UIntPtr.Zero);
                mft.ProcessMessage(TMessageType.MessageNotifyStartOfStream, UIntPtr.Zero);
                return enc;
            }
            catch (Exception ex) { error = "encoder setup failed: " + ex.Message; return null; }
        }

        private bool Set(Guid api, object value)
        {
            if (_api == null) return false;
            try { return _api.SetValue(ref api, ref value) >= 0; } catch { return false; }
        }

        public void RequestKeyframe() => Set(ApiForceKeyFrame, 1u);
        public void SetBitrate(int bps) => Set(ApiMeanBitrate, (uint)Math.Max(100_000, bps));

        public void Encode(ICapturedFrame frame, long ptsUs)
        {
            if (_disposed) return;
            var f = (Nv12Frame)frame;
            var sw = Stopwatch.StartNew();
            using (var buf = MediaFactory.MFCreateMemoryBuffer(f.Length))
            {
                buf.Lock(out IntPtr ptr, out _, out _);
                try { Marshal.Copy(f.Data, 0, ptr, f.Length); } finally { buf.Unlock(); }
                buf.CurrentLength = f.Length;
                using var sample = MediaFactory.MFCreateSample();
                sample.AddBuffer(buf);
                sample.SampleTime = ptsUs * 10;                  // 100 ns units
                sample.SampleDuration = 10_000_000L / _fps;
                _mft.ProcessInput(0, sample, 0);
            }
            Drain(sw.Elapsed.TotalMilliseconds);
        }

        /// <summary>Takes every finished frame out of the encoder.</summary>
        private void Drain(double encodeMs)
        {
            while (!_disposed)
            {
                IMFSample? made = null;
                var odb = new OutputDataBuffer { StreamID = 0 };
                if (!_providesSamples)
                {
                    made = MediaFactory.MFCreateSample();
                    using var ob = MediaFactory.MFCreateMemoryBuffer(_outBufSize);
                    made.AddBuffer(ob);
                    odb.Sample = made;
                }
                try
                {
                    var res = _mft.ProcessOutput(ProcessOutputFlags.None, 1, ref odb, out _);
                    if (res.Code == NeedMoreInput) return;
                    if (res.Code == StreamChange) { _mft.SetOutputType(0, _mft.GetOutputAvailableType(0, 0), 0); continue; }
                    if (res.Failure) throw new InvalidOperationException($"encoder error 0x{res.Code:X8}");
                    var sample = odb.Sample ?? made!;
                    Emit(sample, encodeMs);
                    // Only a sample Media Foundation made is ours to let go of here. Ours comes back in another wrapper around the
                    // same memory: letting go of both freed it twice, and a minute of mirroring ended in a crash.
                    if (_providesSamples) odb.Sample?.Dispose();
                }
                finally { made?.Dispose(); }
            }
        }

        private void Emit(IMFSample sample, double encodeMs)
        {
            using var contiguous = sample.ConvertToContiguousBuffer();
            contiguous.Lock(out IntPtr ptr, out _, out int len);
            var bytes = new byte[len];
            try { Marshal.Copy(ptr, bytes, 0, len); } finally { contiguous.Unlock(); }
            if (len == 0) { _output(new EncodedFrame(sample.SampleTime / 10, false, false, Array.Empty<byte>(), encodeMs)); return; }
            var annexB = H264Stream.EnsureParameterSets(bytes, SequenceHeader(), out _);
            var s = H264Stream.Analyze(annexB);
            _output(new EncodedFrame(sample.SampleTime / 10, s.HasIdr, s.HasSps && s.HasPps, annexB, encodeMs));
        }

        /// <summary>The encoder's SPS+PPS, for keyframes that come without them.</summary>
        private byte[] SequenceHeader()
        {
            if (_headerRead) return _header ?? Array.Empty<byte>();
            try { using var t = _mft.GetOutputCurrentType(0); _header = t.GetBlob(MediaTypeAttributeKeys.MpegSequenceHeader); }
            catch { _header = null; }
            _headerRead = _header != null; // keep asking until the encoder has produced it
            return _header ?? Array.Empty<byte>();
        }

        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            try { _mft.ProcessMessage(TMessageType.MessageNotifyEndOfStream, UIntPtr.Zero); _mft.ProcessMessage(TMessageType.MessageCommandFlush, UIntPtr.Zero); } catch { }
            try { if (_api != null) Marshal.ReleaseComObject(_api); } catch { }
            try { _mft.Dispose(); } catch { }
        }
    }

    /// <summary>Capture and encoding for this PC. Only made after the self-test passed.</summary>
    internal sealed class WindowsMirrorPlatform : IMirrorPlatform
    {
        public MirrorUnavailable? Unavailable => null;
        /// <summary>The fast capture and the encoder take a few ms a picture, so up to 120 a second (no more than the display shows,
        /// see <see cref="MirrorDisplay.Hz"/>). The slower GDI capture gives what it can, at most 60.</summary>
        public int MaxFps => FastCapture.Allowed ? 120 : 60;

        public MirrorDisplay PickDisplay(string? id)
        {
            var mons = Monitors.Enumerate();
            Gdi.GetCursorPos(out var p);
            return Of(mons.FirstOrDefault(x => id != null && x.Device == id) ?? mons.FirstOrDefault(x => x.Bounds.Contains(p.x, p.y))
                      ?? mons.FirstOrDefault(x => x.Primary) ?? mons[0]);
        }

        public IReadOnlyList<MirrorDisplay> Displays()
        {
            var names = MonitorNames.Read();
            return Monitors.Enumerate().OrderBy(m => m.Bounds.Left).ThenBy(m => m.Bounds.Top)
                .Select(m => Of(m) with { Name = names.GetValueOrDefault(m.Device, "") }).ToList();
        }

        /// <summary>The refresh rate of the display named <paramref name="device"/> (\\.\DISPLAY1), 0 when Windows doesn't say.</summary>
        internal static int RefreshRate(string device)
        {
            if (string.IsNullOrEmpty(device)) return 0;
            IntPtr dc = Gdi.CreateDC("DISPLAY", device, null, IntPtr.Zero);
            if (dc == IntPtr.Zero) return 0;
            try { int hz = Gdi.GetDeviceCaps(dc, Gdi.VREFRESH); return hz > 1 ? hz : 0; } // 0 and 1 mean "the hardware's default"
            finally { Gdi.DeleteDC(dc); }
        }

        /// <summary>The display as it is now, or null when it isn't connected.</summary>
        public static MirrorDisplay? Find(string id) => Monitors.Enumerate().FirstOrDefault(x => x.Device == id) is { } m ? Of(m) : null;

        private static MirrorDisplay Of(MonitorInfo m)
        {
            var b = m.Bounds;
            return new MirrorDisplay(b.Left, b.Top, b.Width, b.Height, b.Width, b.Height) { Id = m.Device, Hz = RefreshRate(m.Device) };
        }

        public IMirrorEncoder? CreateEncoder(IReadOnlyList<string> codecs, int w, int h, int fps, int bitrate, Action<EncodedFrame> output)
        {
            if (!codecs.Contains("h264")) return null; // only H.264 here
            var e = MfH264Encoder.Create(w, h, fps, bitrate, output, out var err);
            if (e == null) AirBridge.Net.Log.Warn("mirror: " + err);
            return e;
        }

        public IMirrorCapture? CreateCapture(MirrorDisplay display, int w, int h, int fps, Action<ICapturedFrame> onFrame, Action<string> onStopped, Action<string>? onCursorShape = null)
            => new ScreenCapture(display, w, h, fps, onFrame, onStopped, onCursorShape);
    }

    /// <summary>
    /// What <c>AirBridge.exe --mirror-selftest</c> does, in a child process: start Media Foundation, grab the real screen once,
    /// encode it, and check the result is a proper keyframe (SPS, PPS and IDR). Exit code 0 means this PC can mirror.
    /// The reason for a failure is written to standard output.
    /// </summary>
    public static class WindowsMirrorSelfTest
    {
        public static int Run()
        {
            try
            {
                DpiBootstrap.EnterThread();
                var start = MediaFactory.MFStartup(false);
                if (start.Failure) return Fail($"Media Foundation did not start (0x{start.Code:X8})");
                var platform = new WindowsMirrorPlatform();
                var d = platform.PickDisplay(null);
                if (d.Width < 2 || d.Height < 2) return Fail("no display found");
                var (w, h) = MirrorSourceCore.Fit(d.PixelW, d.PixelH, 640, 360);
                var got = new List<EncodedFrame>();
                int given = 0;
                using var enc = MfH264Encoder.Create(w, h, 30, 1_000_000, got.Add, out var err);
                if (enc == null) return Fail(err ?? "no encoder");
                using var grab = new GdiGrabber(d, w, h);
                for (int i = 0; i < 12 && !got.Any(f => f.AnnexB.Length > 0); i++)
                {
                    var f = grab.Grab(force: true);
                    if (f == null) return Fail("the screen could not be captured");
                    given++;
                    try { enc.Encode(f, 33_333L * (i + 1)); } finally { f.Release(); }
                }
                var key = got.FirstOrDefault(f => f.AnnexB.Length > 0);
                if (key == null) return Fail("the encoder produced no frame");
                if (!key.Keyframe) return Fail("the first frame is not a keyframe");
                if (!key.HasParameterSets) return Fail("the keyframe has no SPS and PPS");
                if (key.AnnexB.Length < 200) return Fail("the keyframe is suspiciously small");
                Console.WriteLine($"ok {w}x{h} {key.AnnexB.Length} bytes, out after {given} in");
                return 0;
            }
            catch (Exception ex) { return Fail(ex.Message); }
        }

        /// <summary><c>--mirror-fasttest</c>: the fast capture (desktop duplication) of the display under the pointer, in a child
        /// process like the test above, because a graphics driver can crash on it. Exit code 0 means it gave a proper picture.</summary>
        public static int RunFast()
        {
            try
            {
                DpiBootstrap.EnterThread();
                var d = new WindowsMirrorPlatform().PickDisplay(null);
                if (d.Width < 2 || d.Height < 2) return Fail("no display found");
                var (w, h) = MirrorSourceCore.Fit(d.PixelW, d.PixelH, 640, 360);
                using var grab = new DxgiGrabber(d.Id, w, h, null);
                var t = Stopwatch.StartNew();
                while (t.ElapsedMilliseconds < 3000)
                {
                    var f = grab.Grab(force: true, waitMs: 50);
                    if (f == null) continue;
                    try
                    {
                        if (f.Length != VideoPixels.Nv12Size(w, h)) return Fail("the picture has the wrong size");
                        Console.WriteLine($"ok {w}x{h} after {t.ElapsedMilliseconds} ms");
                        return 0;
                    }
                    finally { f.Release(); }
                }
                return Fail("no picture in 3 seconds");
            }
            catch (Exception ex) { return Fail(ex.Message); }
        }

        private static int Fail(string why) { Console.WriteLine(why); return 1; }
    }
}
