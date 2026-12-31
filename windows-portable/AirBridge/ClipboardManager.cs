using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using AirBridge.Net;

namespace AirBridge
{
    public enum FilterType { StartsWith, EndsWith, Contains }

    public class ClipboardFilter
    {
        public FilterType Type { get; set; }
        public string Keyword { get; set; } = "";
    }

    /// <summary>
    /// STA-side clipboard access: WM_CLIPBOARDUPDATE listener on a hidden window, safe get/set with retries,
    /// and the user's ignore filters (.\data\filters.json).
    /// </summary>
    public sealed class ClipboardManager
    {
        private const int WM_CLIPBOARDUPDATE = 0x031D;
        private HwndSource? _hwndSource;
        private IntPtr _hwnd;
        /// <summary>The hidden window, to own what <see cref="PutNow"/> puts on the clipboard: after EmptyClipboard with no owner,
        /// Windows refuses SetClipboardData. Static because the setters are; there is one listener.</summary>
        private static IntPtr _owner;

        /// <summary>Raised on the STA thread with the new clipboard text.</summary>
        public event Action<string>? LocalTextChanged;
        /// <summary>Raised on the STA thread when the clipboard holds files and no text is wanted instead (docs/protocol.md 5.1).</summary>
        public event Action<IReadOnlyList<string>>? LocalFilesChanged;
        /// <summary>Raised on the STA thread with a picture on the clipboard, as PNG bytes (only when there is no text or file).</summary>
        public event Action<byte[]>? LocalImageChanged;

        public static List<ClipboardFilter> Filters { get; private set; } = new();
        private static readonly string SettingsPath = Path.Combine(Log.Dir, "filters.json");

        public ClipboardManager() => LoadFilters();

        public static void SaveFilters()
        {
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(SettingsPath)!);
                File.WriteAllText(SettingsPath, JsonSerializer.Serialize(Filters));
            }
            catch (Exception ex) { Log.Error("Failed to save filters", ex); }
        }

        private static void LoadFilters()
        {
            try
            {
                if (File.Exists(SettingsPath))
                    Filters = JsonSerializer.Deserialize<List<ClipboardFilter>>(File.ReadAllText(SettingsPath)) ?? new();
            }
            catch { Filters = new(); }
        }

        public static bool ShouldIgnore(string text)
        {
            if (string.IsNullOrEmpty(text)) return true;
            foreach (var filter in Filters)
            {
                if (string.IsNullOrEmpty(filter.Keyword)) continue;
                if (filter.Type == FilterType.StartsWith && text.StartsWith(filter.Keyword, StringComparison.OrdinalIgnoreCase)) return true;
                if (filter.Type == FilterType.EndsWith && text.EndsWith(filter.Keyword, StringComparison.OrdinalIgnoreCase)) return true;
                if (filter.Type == FilterType.Contains && text.Contains(filter.Keyword, StringComparison.OrdinalIgnoreCase)) return true;
            }
            return false;
        }

        /// <summary>STA: attach the listener to a hidden window's handle (created without showing it).</summary>
        public void Start(Window hiddenWindow)
        {
            _hwnd = new WindowInteropHelper(hiddenWindow).EnsureHandle();
            _owner = _hwnd;
            _hwndSource = HwndSource.FromHwnd(_hwnd);
            _hwndSource.AddHook(HwndHook);
            if (!Win32.AddClipboardFormatListener(_hwnd)) Log.Warn("AddClipboardFormatListener failed");
        }

        public void Stop()
        {
            if (_hwnd != IntPtr.Zero) Win32.RemoveClipboardFormatListener(_hwnd);
            _owner = IntPtr.Zero;
            _hwndSource?.RemoveHook(HwndHook);
        }

        private IntPtr HwndHook(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
        {
            if (msg == WM_CLIPBOARDUPDATE)
            {
                try
                {
                    var snap = ReadSafe();
                    if (snap.Received) return IntPtr.Zero; // it came from another device: it ends here, it is never passed on
                    // Files win over text, text wins over an image (docs/protocol.md 5.1).
                    if (snap.Files is { Count: > 0 }) LocalFilesChanged?.Invoke(snap.Files);
                    else if (!string.IsNullOrEmpty(snap.Text)) LocalTextChanged?.Invoke(snap.Text);
                    else if (snap.Png != null) LocalImageChanged?.Invoke(snap.Png);
                }
                catch (Exception ex) { Log.Error("Clipboard change handling failed", ex); }
            }
            return IntPtr.Zero;
        }

        private readonly record struct Snapshot(string? Text, IReadOnlyList<string>? Files, byte[]? Png, bool Received = false);

        /// <summary>The mark on everything AirBridge puts on the clipboard for another device (docs/protocol.md 5 "No relaying").
        /// It stays with the copy, so it doesn't matter how long it sits there or how often it is looked at.</summary>
        private const string ReceivedFormat = "AirBridge.FromAnotherDevice";

        private static void Put(Action<DataObject> fill)
        {
            var data = new DataObject();
            fill(data);
            data.SetData(ReceivedFormat, "1");
            Clipboard.SetDataObject(data, copy: true);
        }

        /// <summary>STA: the text copied on this PC that is on the clipboard now, or null.</summary>
        public static string? CurrentText() => ReadSafe().Text;

        /// <summary>What is on the clipboard now: files, text or a picture. Password managers mark their copies with
        /// "ExcludeClipboardContentFromMonitorProcessing"; those are never read.</summary>
        private static Snapshot ReadSafe()
        {
            for (int i = 1; i <= 8; i++)
            {
                try
                {
                    var data = Clipboard.GetDataObject();
                    if (data == null || data.GetDataPresent("ExcludeClipboardContentFromMonitorProcessing")) return default;
                    if (data.GetDataPresent(ReceivedFormat)) return new Snapshot(null, null, null, Received: true);
                    if (Clipboard.ContainsFileDropList()) return new Snapshot(null, Clipboard.GetFileDropList().Cast<string>().ToList(), null);
                    if (Clipboard.ContainsText()) return new Snapshot(Clipboard.GetText(), null, null);
                    if (Clipboard.ContainsImage() && Clipboard.GetImage() is { } img) return new Snapshot(null, null, EncodePng(img));
                    return default;
                }
                catch (Exception) { Thread.Sleep(10 * i); } // clipboard busy (COMException/ExternalException)
            }
            Log.Warn("clipboard: another app kept it busy, this copy was not read");
            return default;
        }

        private static byte[] EncodePng(BitmapSource image)
        {
            var enc = new PngBitmapEncoder();
            enc.Frames.Add(BitmapFrame.Create(image));
            using var ms = new MemoryStream();
            enc.Save(ms);
            return ms.ToArray();
        }

        /// <summary>Puts a picture file on the clipboard as an image.</summary>
        public static bool TrySetImageFile(string path)
        {
            BitmapImage bmp;
            try
            {
                bmp = new BitmapImage();
                bmp.BeginInit();
                bmp.CacheOption = BitmapCacheOption.OnLoad;
                bmp.UriSource = new Uri(path);
                bmp.EndInit();
                bmp.Freeze();
            }
            catch (Exception ex) { Log.Warn($"Cannot read the received picture: {ex.Message}"); return false; }
            // Windows' clipboard history (Win+V) leaves out pictures that are too big for it: measured, 9.9 MB of pixels goes in and
            // 15 MB doesn't, and a phone's screenshot is 10 to 30. So a copy that fits first, which Win+V keeps, then the whole one.
            double bytes = bmp.PixelWidth * (double)bmp.PixelHeight * 4;
            if (bytes > HistoryBytes && SetImage(Smaller(path, bmp.PixelHeight * Math.Sqrt(HistoryBytes / bytes))))
            {
                uint mine = GetClipboardSequenceNumber();
                var later = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1000) };
                later.Tick += (_, _) =>
                {
                    later.Stop();
                    if (GetClipboardSequenceNumber() == mine && SetImage(bmp)) Log.Info($"clipboard: picture {bmp.PixelWidth}x{bmp.PixelHeight} ready to paste, a smaller copy in Win+V");
                };
                later.Start();
                return true;
            }
            if (SetImage(bmp)) { Log.Info($"clipboard: picture {bmp.PixelWidth}x{bmp.PixelHeight} ready to paste"); return true; }
            Log.Warn("Could not put the received picture on the clipboard");
            return false;
        }

        private const double HistoryBytes = 9.0 * 1024 * 1024;

        [System.Runtime.InteropServices.DllImport("user32.dll")]
        private static extern uint GetClipboardSequenceNumber();

        private static BitmapSource Smaller(string path, double height)
        {
            var b = new BitmapImage();
            b.BeginInit();
            b.CacheOption = BitmapCacheOption.OnLoad;
            b.DecodePixelHeight = Math.Max(1, (int)height);
            b.UriSource = new Uri(path);
            b.EndInit();
            b.Freeze();
            return b;
        }

        private static bool SetImage(BitmapSource picture) => Set(d => d.SetImage(picture), () => new[] { (CF_DIB, Dib(picture)) });

        /// <summary>The picture as a packed DIB: a BITMAPINFOHEADER, then 32-bit BGRA rows from the bottom up, the way the
        /// clipboard wants it. Windows makes the CF_BITMAP and CF_DIBV5 that other apps ask for out of it.</summary>
        private static byte[] Dib(BitmapSource picture)
        {
            var bgra = picture.Format == PixelFormats.Bgra32 ? picture : new FormatConvertedBitmap(picture, PixelFormats.Bgra32, null, 0);
            int w = bgra.PixelWidth, h = bgra.PixelHeight, stride = w * 4;
            var dib = new byte[40 + stride * h];
            BitConverter.GetBytes(40).CopyTo(dib, 0);           // biSize
            BitConverter.GetBytes(w).CopyTo(dib, 4);
            BitConverter.GetBytes(h).CopyTo(dib, 8);            // positive: bottom row first
            BitConverter.GetBytes((short)1).CopyTo(dib, 12);    // planes
            BitConverter.GetBytes((short)32).CopyTo(dib, 14);   // bits per pixel; compression 0 = BI_RGB
            BitConverter.GetBytes(stride * h).CopyTo(dib, 20);
            for (int y = 0; y < h; y++) bgra.CopyPixels(new Int32Rect(0, y, w, 1), dib, stride, 40 + (h - 1 - y) * stride);
            return dib;
        }

        public static bool TrySetText(string text) =>
            Set(d => d.SetText(text, TextDataFormat.UnicodeText), () => new[] { (CF_UNICODETEXT, Encoding.Unicode.GetBytes(text + '\0')) });

        /// <summary>STA: puts a copy from another device on the clipboard, trying for up to a second: another app may still have
        /// the clipboard open, reading the copy before this one. <paramref name="render"/> makes the copy for <see cref="PutNow"/>;
        /// before <see cref="Start"/> there is no window to own it, and WPF puts it there instead.</summary>
        private static bool Set(Action<DataObject> wpf, Func<(uint Format, byte[] Data)[]> render)
        {
            (uint Format, byte[] Data)[]? formats = null;
            for (int i = 0; i < 20; i++)
            {
                try
                {
                    if (_owner == IntPtr.Zero) { Put(wpf); return true; }
                    if (PutNow(formats ??= render())) return true;
                }
                catch (Exception) { }
                Thread.Sleep(50);
            }
            return false;
        }

        /// <summary>STA: the copy, straight onto the clipboard with the plain Win32 calls. WPF's SetDataObject hands Windows
        /// an object that is only filled in when someone asks, by this thread. Anything that watches the clipboard (Win+V history,
        /// a clipboard manager) asks the moment the copy appears, while this thread is still inside SetDataObject waiting for the
        /// clipboard, and both sides wait until Windows gives up: about 10 seconds for every copy from another device, then a
        /// "Could not set clipboard" in the log. A copy that is already there when the clipboard closes needs nobody to answer.</summary>
        private static bool PutNow((uint Format, byte[] Data)[] formats)
        {
            // The mark goes in first, with the copy, so the copy never shows up on the clipboard without it.
            var mem = new (uint Format, IntPtr Mem)[formats.Length + 1];
            mem[0] = (ReceivedFormatId, Alloc(Encoding.Unicode.GetBytes("1\0")));
            for (int i = 0; i < formats.Length; i++) mem[i + 1] = (formats[i].Format, Alloc(formats[i].Data));
            try
            {
                if (mem.Any(m => m.Mem == IntPtr.Zero) || !OpenClipboard(_owner)) return false;
                try
                {
                    if (!EmptyClipboard()) return false;
                    for (int i = 0; i < mem.Length; i++)
                    {
                        if (SetClipboardData(mem[i].Format, mem[i].Mem) == IntPtr.Zero) return false;
                        mem[i].Mem = IntPtr.Zero; // Windows owns it now
                    }
                    return true;
                }
                finally { CloseClipboard(); }
            }
            finally
            {
                foreach (var m in mem) if (m.Mem != IntPtr.Zero) GlobalFree(m.Mem);
            }
        }

        /// <summary>The bytes in a movable global block, the way the clipboard wants them.</summary>
        private static IntPtr Alloc(byte[] data)
        {
            IntPtr mem = GlobalAlloc(GMEM_MOVEABLE, (UIntPtr)Math.Max(1, data.Length));
            if (mem == IntPtr.Zero) return IntPtr.Zero;
            IntPtr p = GlobalLock(mem);
            if (p == IntPtr.Zero) { GlobalFree(mem); return IntPtr.Zero; }
            try { Marshal.Copy(data, 0, p, data.Length); }
            finally { GlobalUnlock(mem); }
            return mem;
        }

        private const uint CF_UNICODETEXT = 13, CF_HDROP = 15, CF_DIB = 8;
        private const uint GMEM_MOVEABLE = 0x0002;
        private static readonly uint ReceivedFormatId = RegisterClipboardFormat(ReceivedFormat);
        private static readonly uint DropEffectId = RegisterClipboardFormat("Preferred DropEffect");

        [DllImport("user32.dll", SetLastError = true)] private static extern bool OpenClipboard(IntPtr owner);
        [DllImport("user32.dll", SetLastError = true)] private static extern bool CloseClipboard();
        [DllImport("user32.dll", SetLastError = true)] private static extern bool EmptyClipboard();
        [DllImport("user32.dll", SetLastError = true)] private static extern IntPtr SetClipboardData(uint format, IntPtr mem);
        [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)] private static extern uint RegisterClipboardFormat(string name);
        [DllImport("kernel32.dll", SetLastError = true)] private static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);
        [DllImport("kernel32.dll", SetLastError = true)] private static extern IntPtr GlobalLock(IntPtr mem);
        [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GlobalUnlock(IntPtr mem);
        [DllImport("kernel32.dll", SetLastError = true)] private static extern IntPtr GlobalFree(IntPtr mem);

        public static bool TrySetFiles(StringCollection paths)
        {
            // Copy, not move, as Explorer says when it copies files (DROPEFFECT_COPY).
            if (Set(d => d.SetFileDropList(paths), () => new[] { (CF_HDROP, DropFiles(paths)), (DropEffectId, BitConverter.GetBytes(1)) })) return true;
            Log.Warn("Could not put received files on the clipboard");
            return false;
        }

        /// <summary>The file list as CF_HDROP wants it: a DROPFILES header (where the names start, and "they are UTF-16"),
        /// then each full path with its zero, and one more zero at the end.</summary>
        private static byte[] DropFiles(StringCollection paths)
        {
            var names = Encoding.Unicode.GetBytes(string.Concat(paths.Cast<string>().Select(p => p + '\0')) + '\0');
            var drop = new byte[20 + names.Length];
            BitConverter.GetBytes(20).CopyTo(drop, 0);  // pFiles: right after the header
            BitConverter.GetBytes(1).CopyTo(drop, 16);  // fWide
            names.CopyTo(drop, 20);
            return drop;
        }
    }
}
