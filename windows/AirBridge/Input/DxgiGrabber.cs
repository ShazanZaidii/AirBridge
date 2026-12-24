using System;
using System.Runtime.InteropServices;

namespace AirBridge.Input
{
    /// <summary>
    /// Grabs one display with desktop duplication: the picture stays on the graphics card, which also scales it and makes the
    /// NV12, so only the finished small picture is copied to memory. A few milliseconds instead of the 40 and more a scaled GDI
    /// copy takes on a 2560x1440 screen. The few COM calls it needs are made by their place in the interface (d3d11.h, dxgi1_2.h),
    /// so no further library is shipped for it. Not thread safe: use it from one thread. Throws when this PC or this display
    /// can't do it (a turned display, a second graphics card, a remote session): the caller then uses <see cref="GdiGrabber"/>.
    /// </summary>
    internal sealed unsafe class DxgiGrabber : IScreenGrabber
    {
        private const int WaitTimeout = unchecked((int)0x887A0027), AccessLost = unchecked((int)0x887A0026);
        private const uint Bgra = 87, Nv12 = 103;

        private readonly string _device;
        private readonly int _w, _h;
        private readonly ScreenCursor _cursor;
        private IntPtr _dev, _ctx, _videoDev, _videoCtx, _output;
        private IntPtr _dup, _desk, _shown, _nv12, _staging, _enum, _proc, _in, _out;
        private int _srcW, _srcH, _left, _top;
        private bool _have;

        public int Failures { get; private set; }

        public DxgiGrabber(string device, int w, int h, Action<string>? onCursorShape)
        {
            _device = device; _w = w; _h = h; _cursor = new ScreenCursor(onCursorShape);
            try { OpenDevice(); OpenDuplication(); }
            catch { Dispose(); throw; }
        }

        // ---------------------------------------------------------------- the picture

        public Nv12Frame? Grab(bool force, int waitMs)
        {
            bool cursorMoved = _cursor.Update();
            if (_dup == IntPtr.Zero && !Reopen(waitMs)) return null;

            FrameInfo info;
            IntPtr res = IntPtr.Zero;
            int hr = ((delegate* unmanaged<IntPtr, uint, FrameInfo*, IntPtr*, int>)Fn(_dup, 8))(_dup, (uint)waitMs, &info, &res); // AcquireNextFrame
            bool changed = false;
            if (hr >= 0)
            {
                try
                {
                    if (info.LastPresentTime != 0) // else only the pointer moved, and the very first picture is still empty
                    {
                        IntPtr tex = Query(res, IidTexture2D);
                        try { Copy(_desk, tex); } finally { Release(ref tex); }
                        changed = _have = true;
                    }
                }
                finally { Release(ref res); ((delegate* unmanaged<IntPtr, int>)Fn(_dup, 14))(_dup); } // ReleaseFrame
            }
            else if (hr != WaitTimeout)
            {
                // The display changed its mode, or a full-screen or secure desktop took over: open it again at the next call.
                CloseDuplication();
                Failures++;
                return null;
            }
            Failures = 0;
            if (!_have || (!changed && !cursorMoved && !force)) return null;
            return Convert();
        }

        private Nv12Frame Convert()
        {
            Copy(_shown, _desk);
            if (_cursor.Drawn) DrawCursor();
            var s = new Stream { Enable = 1, Input = _in };
            Check(((delegate* unmanaged<IntPtr, IntPtr, IntPtr, uint, uint, Stream*, int>)Fn(_videoCtx, 53))(_videoCtx, _proc, _out, 0, 1, &s), "convert"); // VideoProcessorBlt
            Copy(_staging, _nv12);
            Mapped m;
            Check(((delegate* unmanaged<IntPtr, IntPtr, uint, uint, uint, Mapped*, int>)Fn(_ctx, 14))(_ctx, _staging, 0, 1 /* read */, 0, &m), "read back"); // Map
            try
            {
                var f = new Nv12Frame(VideoPixels.Nv12Size(_w, _h));
                // The luma rows, then half as many rows of chroma, each as long as a luma row.
                for (int y = 0; y < _h + _h / 2; y++)
                    new ReadOnlySpan<byte>((byte*)m.Data + (long)y * m.RowPitch, _w).CopyTo(f.Data.AsSpan(y * _w, _w));
                return f;
            }
            finally { ((delegate* unmanaged<IntPtr, IntPtr, uint, void>)Fn(_ctx, 15))(_ctx, _staging, 0); } // Unmap
        }

        private void DrawCursor()
        {
            IntPtr surface = Query(_shown, IidSurface1);
            try
            {
                IntPtr dc;
                if (((delegate* unmanaged<IntPtr, int, IntPtr*, int>)Fn(surface, 11))(surface, 0, &dc) < 0) return; // GetDC
                try { _cursor.Draw(dc, _left, _top, 1, 1, _srcW, _srcH); }
                finally { ((delegate* unmanaged<IntPtr, void*, int>)Fn(surface, 12))(surface, null); } // ReleaseDC
            }
            finally { Release(ref surface); }
        }

        private void Copy(IntPtr to, IntPtr from) => ((delegate* unmanaged<IntPtr, IntPtr, IntPtr, void>)Fn(_ctx, 47))(_ctx, to, from); // CopyResource

        // ---------------------------------------------------------------- set-up

        private void OpenDevice()
        {
            Guid iid = IidFactory1;
            IntPtr factory;
            Check(CreateDXGIFactory1(&iid, &factory), "graphics factory");
            try
            {
                for (uint a = 0; _output == IntPtr.Zero; a++)
                {
                    IntPtr adapter;
                    if (((delegate* unmanaged<IntPtr, uint, IntPtr*, int>)Fn(factory, 7))(factory, a, &adapter) < 0) break; // EnumAdapters
                    try
                    {
                        for (uint o = 0; ; o++)
                        {
                            IntPtr output;
                            if (((delegate* unmanaged<IntPtr, uint, IntPtr*, int>)Fn(adapter, 7))(adapter, o, &output) < 0) break; // EnumOutputs
                            try
                            {
                                if (!string.Equals(Desc(output).Name, _device, StringComparison.OrdinalIgnoreCase)) continue;
                                _output = Query(output, IidOutput1);
                            }
                            finally { Release(ref output); }
                            // The duplication only works on the graphics card this display is connected to.
                            IntPtr dev, ctx;
                            Check(D3D11CreateDevice(adapter, 0, IntPtr.Zero, 0x20 | 0x800 /* BGRA, video */, null, 0, 7, &dev, null, &ctx), "graphics device");
                            _dev = dev; _ctx = ctx;
                            break;
                        }
                    }
                    finally { Release(ref adapter); }
                }
            }
            finally { Release(ref factory); }
            if (_output == IntPtr.Zero) throw new InvalidOperationException("display not found");
            _videoDev = Query(_dev, IidVideoDevice);
            _videoCtx = Query(_ctx, IidVideoContext);
        }

        private void OpenDuplication()
        {
            var d = Desc(_output);
            if (d.Rotation > 1) throw new NotSupportedException("a turned display");
            IntPtr dup;
            Check(((delegate* unmanaged<IntPtr, IntPtr, IntPtr*, int>)Fn(_output, 22))(_output, _dev, &dup), "desktop duplication"); // DuplicateOutput
            _dup = dup; _have = false;
            _left = d.Left; _top = d.Top;
            int w = d.Right - d.Left, h = d.Bottom - d.Top;
            if (w == _srcW && h == _srcH) return;
            CloseTextures();
            _srcW = w; _srcH = h;
            _desk = Texture(w, h, Bgra, bind: 0x20 | 0x8, misc: 0);
            _shown = Texture(w, h, Bgra, bind: 0x20 | 0x8, misc: 0x200 /* GDI may draw on it: the pointer */);
            _nv12 = Texture(_w, _h, Nv12, bind: 0x20, misc: 0);
            _staging = Texture(_w, _h, Nv12, bind: 0, misc: 0, staging: true);

            var c = new ContentDesc { InRateN = 60, InRateD = 1, InW = (uint)w, InH = (uint)h, OutRateN = 60, OutRateD = 1, OutW = (uint)_w, OutH = (uint)_h };
            IntPtr p;
            Check(((delegate* unmanaged<IntPtr, ContentDesc*, IntPtr*, int>)Fn(_videoDev, 10))(_videoDev, &c, &p), "video processor"); // CreateVideoProcessorEnumerator
            _enum = p;
            Check(((delegate* unmanaged<IntPtr, IntPtr, uint, IntPtr*, int>)Fn(_videoDev, 4))(_videoDev, _enum, 0, &p), "video processor"); // CreateVideoProcessor
            _proc = p;
            var iv = stackalloc uint[4] { 0, 1 /* 2D texture */, 0, 0 };
            Check(((delegate* unmanaged<IntPtr, IntPtr, IntPtr, void*, IntPtr*, int>)Fn(_videoDev, 8))(_videoDev, _shown, _enum, iv, &p), "video input"); // CreateVideoProcessorInputView
            _in = p;
            var ov = stackalloc uint[4] { 1 /* 2D texture */, 0, 0, 0 };
            Check(((delegate* unmanaged<IntPtr, IntPtr, IntPtr, void*, IntPtr*, int>)Fn(_videoDev, 9))(_videoDev, _nv12, _enum, ov, &p), "video output"); // CreateVideoProcessorOutputView
            _out = p;
            // The same colours as VideoPixels makes: full-range RGB in, BT.709 with limited range out. No picture "improvements".
            uint rgb = 0, yuv = 1u << 2 | 1u << 4;
            ((delegate* unmanaged<IntPtr, IntPtr, uint, uint*, void>)Fn(_videoCtx, 28))(_videoCtx, _proc, 0, &rgb); // VideoProcessorSetStreamColorSpace
            ((delegate* unmanaged<IntPtr, IntPtr, uint*, void>)Fn(_videoCtx, 15))(_videoCtx, _proc, &yuv); // VideoProcessorSetOutputColorSpace
            ((delegate* unmanaged<IntPtr, IntPtr, uint, int, void>)Fn(_videoCtx, 37))(_videoCtx, _proc, 0, 0); // VideoProcessorSetStreamAutoProcessingMode
        }

        private bool Reopen(int waitMs)
        {
            try { OpenDuplication(); return true; }
            catch (Exception) { CloseDuplication(); Failures++; System.Threading.Thread.Sleep(Math.Max(1, waitMs)); return false; }
        }

        private IntPtr Texture(int w, int h, uint format, uint bind, uint misc, bool staging = false)
        {
            var d = stackalloc uint[11] { (uint)w, (uint)h, 1, 1, format, 1, 0, staging ? 3u : 0u, bind, staging ? 0x20000u : 0u, misc };
            IntPtr t;
            Check(((delegate* unmanaged<IntPtr, void*, void*, IntPtr*, int>)Fn(_dev, 5))(_dev, d, null, &t), "texture"); // CreateTexture2D
            return t;
        }

        private static (string Name, int Left, int Top, int Right, int Bottom, uint Rotation) Desc(IntPtr output)
        {
            OutputDesc d;
            Check(((delegate* unmanaged<IntPtr, OutputDesc*, int>)Fn(output, 7))(output, &d), "display description"); // GetDesc
            return (new string(d.Name), d.Left, d.Top, d.Right, d.Bottom, d.Rotation);
        }

        private void CloseDuplication() { Release(ref _dup); _have = false; }

        private void CloseTextures()
        {
            Release(ref _in); Release(ref _out); Release(ref _proc); Release(ref _enum);
            Release(ref _desk); Release(ref _shown); Release(ref _nv12); Release(ref _staging);
            _srcW = _srcH = 0;
        }

        public void Dispose()
        {
            CloseDuplication(); CloseTextures();
            Release(ref _output); Release(ref _videoCtx); Release(ref _videoDev); Release(ref _ctx); Release(ref _dev);
        }

        // ---------------------------------------------------------------- COM

        private static readonly Guid IidFactory1 = new("770aae78-f26f-4dba-a829-253c83d1b387");
        private static readonly Guid IidOutput1 = new("00cddea8-939b-4b83-a340-a685226666cc");
        private static readonly Guid IidSurface1 = new("4ae63092-6327-4c1b-80ae-bfe12ea32b86");
        private static readonly Guid IidTexture2D = new("6f15aaf2-d208-4e89-9ab4-489535d34f9c");
        private static readonly Guid IidVideoDevice = new("10ec4d5b-975a-4689-b9e4-d0aac30fe333");
        private static readonly Guid IidVideoContext = new("61f21c45-3c0e-4a74-9cea-67100d9ad5e4");

        [DllImport("dxgi.dll")] private static extern int CreateDXGIFactory1(Guid* iid, IntPtr* factory);
        [DllImport("d3d11.dll")] private static extern int D3D11CreateDevice(IntPtr adapter, int driverType, IntPtr software, uint flags, void* levels, uint levelCount, uint sdk, IntPtr* device, void* level, IntPtr* context);

        /// <summary>The function at <paramref name="slot"/> of a COM object.</summary>
        private static void* Fn(IntPtr o, int slot) => (*(void***)o)[slot];

        private static IntPtr Query(IntPtr o, Guid iid)
        {
            IntPtr r;
            Check(((delegate* unmanaged<IntPtr, Guid*, IntPtr*, int>)Fn(o, 0))(o, &iid, &r), "interface");
            return r;
        }

        private static void Release(ref IntPtr o) { if (o != IntPtr.Zero) Marshal.Release(o); o = IntPtr.Zero; }
        private static void Check(int hr, string what) { if (hr < 0) throw new InvalidOperationException($"{what}: 0x{hr:X8}"); }

        [StructLayout(LayoutKind.Sequential)] private struct FrameInfo { public long LastPresentTime, LastMouseUpdateTime; public uint Frames; public int Coalesced, Masked, X, Y, Visible; public uint Metadata, PointerShape; }
        [StructLayout(LayoutKind.Sequential)] private struct OutputDesc { public fixed char Name[32]; public int Left, Top, Right, Bottom, Attached; public uint Rotation; public IntPtr Monitor; }
        [StructLayout(LayoutKind.Sequential)] private struct ContentDesc { public uint FrameFormat, InRateN, InRateD, InW, InH, OutRateN, OutRateD, OutW, OutH, Usage; }
        [StructLayout(LayoutKind.Sequential)] private struct Mapped { public IntPtr Data; public uint RowPitch, DepthPitch; }
        [StructLayout(LayoutKind.Sequential)] private struct Stream { public int Enable; public uint OutputIndex, InputFrame, Past, Future; public IntPtr PastViews, Input, FutureViews, PastRight, InputRight, FutureRight; }
    }
}
