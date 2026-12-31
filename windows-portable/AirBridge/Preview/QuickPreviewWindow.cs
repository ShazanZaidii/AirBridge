using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using AirBridge.Net;

namespace AirBridge.Preview
{
    /// <summary>The preview itself: pictures, video, sound, PDF, text and code; anything else as its thumbnail with what it is.
    /// It never takes the keyboard from Explorer.</summary>
    internal sealed class QuickPreviewWindow : Window
    {
        private static readonly HashSet<string> Pictures = Set("jpg jpeg jpe jfif png gif bmp tif tiff webp heic heif avif ico dng"),
            Videos = Set("mp4 m4v mov wmv avi mkv webm mpg mpeg 3gp"), Sounds = Set("mp3 m4a aac wav wma flac ogg opus"),
            Never = Set("exe dll msi sys zip 7z rar gz iso cab docx xlsx pptx doc xls ppt psd db dat bin lnk");
        private static HashSet<string> Set(string s) => s.Split(' ').ToHashSet(StringComparer.OrdinalIgnoreCase);
        private const double Head = 46;
        private const int TextBytes = 400_000;

        private readonly TextBlock _name = new(), _what = new();
        private readonly ContentControl _body = new() { Focusable = false, HorizontalContentAlignment = HorizontalAlignment.Stretch, VerticalContentAlignment = VerticalAlignment.Stretch };
        private string _path = "";
        private int _asked; // only the newest file is shown, however late an older one is ready
        private MediaElement? _media;
        private DispatcherTimer? _progress;

        private static T Res<T>(string key) where T : class => (T)Application.Current.FindResource(key);

        public QuickPreviewWindow()
        {
            Title = Words.T("Preview");
            WindowStyle = WindowStyle.None;
            ResizeMode = ResizeMode.NoResize;
            ShowInTaskbar = false;
            ShowActivated = false;
            Topmost = true;
            UseLayoutRounding = true;
            Background = Res<Brush>("AB.Charcoal");

            _name.Style = Res<Style>("AB.Text");
            _name.FontWeight = FontWeights.SemiBold;
            _name.TextTrimming = TextTrimming.CharacterEllipsis;
            _name.TextWrapping = TextWrapping.NoWrap;
            _what.Style = Res<Style>("AB.Text.Caption");
            _what.TextWrapping = TextWrapping.NoWrap;
            _what.Margin = new Thickness(10, 1, 12, 0);
            _what.VerticalAlignment = _name.VerticalAlignment = VerticalAlignment.Center;

            var close = new Button { Style = Res<Style>("AB.Button.Icon"), Content = Res<string>("AB.G.Close"), Focusable = false, ToolTip = Words.T("Close (Space)"), Margin = new Thickness(0, 0, 8, 0) };
            System.Windows.Automation.AutomationProperties.SetName(close, Words.T("Close"));
            close.Click += (_, _) => Close();
            var open = new Button { Style = Res<Style>("AB.Button"), Content = Words.T("Open"), Focusable = false, VerticalAlignment = VerticalAlignment.Center, MinHeight = 28, Height = 28, Padding = new Thickness(14, 0, 14, 0) };
            open.Click += (_, _) =>
            {
                try { Process.Start(new ProcessStartInfo(_path) { UseShellExecute = true }); } catch (Exception ex) { Log.Warn("preview: " + ex.Message); }
                Close();
            };
            var head = new DockPanel { Height = Head, Background = Brushes.Transparent };
            DockPanel.SetDock(close, Dock.Left);
            close.Margin = new Thickness(8, 0, 4, 0);
            DockPanel.SetDock(open, Dock.Right);
            open.Margin = new Thickness(0, 0, 10, 0);
            DockPanel.SetDock(_what, Dock.Right);
            head.Children.Add(close);
            head.Children.Add(open);
            head.Children.Add(_what);
            head.Children.Add(_name);
            head.MouseLeftButtonDown += (_, e) => { if (e.ButtonState == MouseButtonState.Pressed) try { DragMove(); } catch { } };

            var root = new DockPanel();
            DockPanel.SetDock(head, Dock.Top);
            root.Children.Add(head);
            root.Children.Add(_body);
            Content = new Border { BorderBrush = Res<Brush>("AB.Hairline"), BorderThickness = new Thickness(1), Child = root };

            UiKit.Dark(this);
            SourceInitialized += (_, _) =>
            {
                var h = new WindowInteropHelper(this).Handle;
                SetWindowLongPtr(h, -20, (IntPtr)((long)GetWindowLongPtr(h, -20) | 0x08000000 | 0x80)); // never active, not in Alt+Tab
                int round = 2;
                try { DwmSetWindowAttribute(h, 33, ref round, sizeof(int)); } catch { }
            };
            Closed += (_, _) => { _asked++; StopMedia(); };
        }

        /// <summary>Shows <paramref name="path"/>; what was shown before stays until this one is ready.</summary>
        public async void Present(string path)
        {
            int me = ++_asked;
            _path = path;
            try
            {
                var page = await Load(path);
                if (me != _asked) { page.Dispose?.Invoke(); return; }
                StopMedia();
                _name.Text = Path.GetFileName(path.TrimEnd('\\')) is { Length: > 0 } n ? n : path;
                _what.Text = page.What;
                Place(page.Size);
                _body.Content = page.View;
                page.Shown?.Invoke();
                if (!IsVisible) Show();
            }
            catch (Exception ex)
            {
                Log.Warn("preview: " + ex.Message);
                if (me == _asked && !IsVisible) Close();
            }
        }

        private sealed record Page(FrameworkElement View, Size Size, string What, Action? Shown = null, Action? Dispose = null);

        private static Size Room()
        {
            var a = SystemParameters.WorkArea;
            return new Size(Math.Floor(a.Width * 0.8), Math.Floor(a.Height * 0.86 - Head));
        }

        private void Place(Size s)
        {
            var a = SystemParameters.WorkArea;
            Width = Math.Max(420, Math.Round(s.Width) + 2);
            Height = Math.Max(160, Math.Round(s.Height) + Head + 2);
            Left = a.Left + Math.Round((a.Width - Width) / 2);
            Top = a.Top + Math.Round((a.Height - Height) / 2);
        }

        private async Task<Page> Load(string path)
        {
            if (Directory.Exists(path)) return await Other(path);
            string ext = Path.GetExtension(path).TrimStart('.');
            var info = new FileInfo(path);
            // A file that is only in the cloud would be downloaded by looking at it.
            if (((int)info.Attributes & 0x00441000) != 0) return await Other(path);
            try
            {
                if (Pictures.Contains(ext)) return await Picture(path, info);
                if (Videos.Contains(ext) || Sounds.Contains(ext)) return Media(path, info, Videos.Contains(ext));
                if (ext.Equals("pdf", StringComparison.OrdinalIgnoreCase)) return await Pdf(path, info);
                if (!Never.Contains(ext) && await ReadWords(path) is { } text) return Text(text, info);
            }
            catch (Exception ex) { Log.Info($"preview: .{ext} as a thumbnail: {ex.Message}"); }
            return await Other(path);
        }

        // ---------------------------------------------------------------- pictures

        private static async Task<Page> Picture(string path, FileInfo info)
        {
            var room = Room();
            double scale = VisualTreeHelper.GetDpi(Application.Current.MainWindow ?? new Window()).DpiScaleX;
            var (img, w, h) = await Task.Run(() =>
            {
                using var s = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                var frame = BitmapDecoder.Create(s, BitmapCreateOptions.DelayCreation | BitmapCreateOptions.IgnoreColorProfile, BitmapCacheOption.None).Frames[0];
                int pw = frame.PixelWidth, ph = frame.PixelHeight, turn = 0;
                try { turn = (frame.Metadata as BitmapMetadata)?.GetQuery("System.Photo.Orientation") is ushort o ? o switch { 3 => 180, 6 => 90, 8 => 270, _ => 0 } : 0; } catch { }
                s.Position = 0;
                var b = new BitmapImage();
                b.BeginInit();
                b.CacheOption = BitmapCacheOption.OnLoad;
                b.CreateOptions = BitmapCreateOptions.IgnoreColorProfile;
                b.StreamSource = s;
                double longest = Math.Max(room.Width, room.Height) * scale;
                if (Math.Max(pw, ph) > longest) { if (pw >= ph) b.DecodePixelWidth = (int)longest; else b.DecodePixelHeight = (int)longest; }
                b.EndInit();
                BitmapSource shown = b;
                if (turn != 0) { shown = new TransformedBitmap(b, new RotateTransform(turn)); if (turn != 180) (pw, ph) = (ph, pw); }
                shown.Freeze();
                return (shown, pw, ph);
            });
            double fit = Math.Min(1, Math.Min(room.Width / (w / scale), room.Height / (h / scale)));
            var size = new Size(w / scale * fit, h / scale * fit);
            var view = new Image { Source = img, Stretch = Stretch.Uniform, MaxWidth = size.Width, MaxHeight = size.Height };
            RenderOptions.SetBitmapScalingMode(view, BitmapScalingMode.HighQuality);
            return new Page(view, size, $"{w} × {h} · {Bytes(info.Length)}");
        }

        // ---------------------------------------------------------------- video and sound

        private Page Media(string path, FileInfo info, bool video)
        {
            var room = Room();
            var size = video ? new Size(Math.Min(room.Width, 960), Math.Min(room.Height, 540)) : new Size(460, 110);
            var m = new MediaElement { LoadedBehavior = MediaState.Manual, UnloadedBehavior = MediaState.Close, ScrubbingEnabled = true, Stretch = Stretch.Uniform, Source = new Uri(path) };
            var played = new Border { Background = Res<Brush>("AB.Foreground"), CornerRadius = new CornerRadius(2), HorizontalAlignment = HorizontalAlignment.Left, Width = 0 };
            var track = new Grid { Height = 4, VerticalAlignment = VerticalAlignment.Center, Children = { new Border { Background = Res<Brush>("AB.Hairline"), CornerRadius = new CornerRadius(2) }, played } };
            var bar = new Border { Height = 24, Background = Brushes.Transparent, Child = track, Cursor = Cursors.Hand };
            var time = new TextBlock { Style = Res<Style>("AB.Text.Caption"), Text = "0:00", Margin = new Thickness(12, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
            var glyph = new TextBlock { Style = Res<Style>("AB.Glyph"), Text = "", FontSize = 14, Width = 26, VerticalAlignment = VerticalAlignment.Center };
            var play = new Border { Background = Brushes.Transparent, Child = glyph, Cursor = Cursors.Hand };
            System.Windows.Automation.AutomationProperties.SetName(play, Words.T("Play or pause"));
            bool running = true;
            void Toggle() { running = !running; if (running) m.Play(); else m.Pause(); glyph.Text = running ? "" : ""; }
            void Tick()
            {
                if (!m.NaturalDuration.HasTimeSpan) return;
                var all = m.NaturalDuration.TimeSpan;
                played.Width = track.ActualWidth * Math.Clamp(m.Position.TotalSeconds / Math.Max(0.1, all.TotalSeconds), 0, 1);
                time.Text = $"{Clock(m.Position)} / {Clock(all)}";
            }
            play.MouseLeftButtonUp += (_, _) => Toggle();
            m.MouseLeftButtonUp += (_, _) => Toggle();
            void Seek(MouseEventArgs e) { if (m.NaturalDuration.HasTimeSpan) { m.Position = m.NaturalDuration.TimeSpan * Math.Clamp(e.GetPosition(track).X / Math.Max(1, track.ActualWidth), 0, 1); Tick(); } }
            bar.MouseLeftButtonDown += (_, e) => { bar.CaptureMouse(); Seek(e); };
            bar.MouseMove += (_, e) => { if (bar.IsMouseCaptured) Seek(e); };
            bar.MouseLeftButtonUp += (_, _) => bar.ReleaseMouseCapture();

            var controls = new DockPanel { Margin = new Thickness(14, 6, 16, 10) };
            DockPanel.SetDock(play, Dock.Left);
            DockPanel.SetDock(time, Dock.Right);
            controls.Children.Add(play);
            controls.Children.Add(time);
            controls.Children.Add(bar);
            var view = new DockPanel();
            DockPanel.SetDock(controls, Dock.Bottom);
            view.Children.Add(controls);
            view.Children.Add(m);
            const double controlsHeight = 40;
            m.MediaEnded += (_, _) => { m.Position = TimeSpan.Zero; m.Pause(); running = false; glyph.Text = ""; };
            m.MediaOpened += (_, _) =>
            {
                if (!video || _media != m || m.NaturalVideoWidth == 0) return;
                double f = Math.Min(1, Math.Min(room.Width / m.NaturalVideoWidth, (room.Height - controlsHeight) / m.NaturalVideoHeight));
                Place(new Size(m.NaturalVideoWidth * f, m.NaturalVideoHeight * f + controlsHeight));
                _what.Text = $"{m.NaturalVideoWidth} × {m.NaturalVideoHeight} · {Bytes(info.Length)}";
            };
            m.MediaFailed += async (_, e) => // a format this PC has no decoder for
            {
                Log.Info("preview: can't play it here: " + e.ErrorException?.Message);
                int me = _asked;
                var page = await Other(path);
                if (me != _asked || _media != m) return;
                StopMedia();
                Place(page.Size);
                _body.Content = page.View;
                _what.Text = page.What;
            };
            return new Page(view, size, Bytes(info.Length), Shown: () =>
            {
                _media = m;
                _progress = new DispatcherTimer(TimeSpan.FromMilliseconds(100), DispatcherPriority.Background, (_, _) => Tick(), Dispatcher);
                _progress.Start();
                m.Play();
            });
        }

        private void StopMedia()
        {
            _progress?.Stop();
            _progress = null;
            try { _media?.Close(); } catch { }
            _media = null;
        }

        private static string Clock(TimeSpan t) => t.TotalHours >= 1 ? $"{(int)t.TotalHours}:{t.Minutes:00}:{t.Seconds:00}" : $"{t.Minutes}:{t.Seconds:00}";

        // ---------------------------------------------------------------- PDF (Windows' own reader)

        private static async Task<Page> Pdf(string path, FileInfo info)
        {
            var file = await Windows.Storage.StorageFile.GetFileFromPathAsync(path);
            var doc = await Windows.Data.Pdf.PdfDocument.LoadFromFileAsync(file);
            var room = Room();
            double width = Math.Min(760, room.Width - 40);
            var pages = new List<Image>();
            var column = new StackPanel { Margin = new Thickness(14, 0, 14, 14) };
            for (uint i = 0; i < doc.PageCount; i++)
            {
                using var p = doc.GetPage(i);
                var img = new Image { Width = width, Height = Math.Round(width * p.Size.Height / Math.Max(1, p.Size.Width)), Stretch = Stretch.Fill };
                pages.Add(img);
                column.Children.Add(new Border { Background = Brushes.White, Child = img, Margin = new Thickness(0, 0, 0, 10), HorizontalAlignment = HorizontalAlignment.Center });
            }
            var scroll = new ScrollViewer { Content = column, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Focusable = false, Style = Res<Style>("AB.ScrollViewer") };
            bool busy = false;
            // Only the pages in and next to view are drawn; the others give their memory back.
            async Task Draw()
            {
                if (busy) return;
                busy = true;
                try
                {
                    double view = Math.Max(scroll.ViewportHeight, 400), top = 0;
                    for (int i = 0; i < pages.Count; i++)
                    {
                        double h = pages[i].Height + 10;
                        bool near = top + h > scroll.VerticalOffset - view && top < scroll.VerticalOffset + 2 * view;
                        top += h;
                        if (!near) { pages[i].Source = null; continue; }
                        if (pages[i].Source != null) continue;
                        using var p = doc.GetPage((uint)i);
                        using var ras = new Windows.Storage.Streams.InMemoryRandomAccessStream();
                        await p.RenderToStreamAsync(ras, new Windows.Data.Pdf.PdfPageRenderOptions { DestinationWidth = (uint)(width * 1.5) });
                        var b = new BitmapImage();
                        b.BeginInit();
                        b.CacheOption = BitmapCacheOption.OnLoad;
                        b.StreamSource = ras.AsStreamForRead();
                        b.EndInit();
                        b.Freeze();
                        pages[i].Source = b;
                    }
                }
                catch (Exception ex) { Log.Info("preview: PDF page: " + ex.Message); }
                finally { busy = false; }
            }
            scroll.ScrollChanged += (_, _) => _ = Draw();
            double first = pages.Count > 0 ? pages[0].Height + 14 : 300;
            return new Page(scroll, new Size(width + 40, Math.Min(room.Height, pages.Count > 1 ? room.Height : first)),
                (doc.PageCount == 1 ? Words.T("1 page") : Words.T("{0} pages", doc.PageCount)) + $" · {Bytes(info.Length)}", Shown: () => _ = Draw());
        }

        // ---------------------------------------------------------------- text and code

        /// <summary>The beginning of the file as text, or null when it isn't text.</summary>
        private static Task<string?> ReadWords(string path) => Task.Run(() =>
        {
            using var s = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            var buf = new byte[(int)Math.Min(TextBytes, s.Length)];
            int n = s.ReadAtLeast(buf, buf.Length, throwOnEndOfStream: false);
            var b = buf.AsSpan(0, n);
            bool cut = s.Length > n;
            string text;
            if (b.StartsWith(new byte[] { 0xFF, 0xFE })) text = Encoding.Unicode.GetString(b[2..]);
            else if (b.StartsWith(new byte[] { 0xFE, 0xFF })) text = Encoding.BigEndianUnicode.GetString(b[2..]);
            else
            {
                if (b.IndexOf((byte)0) >= 0) return null;
                if (b.StartsWith(new byte[] { 0xEF, 0xBB, 0xBF })) b = b[3..];
                // The cut may fall inside a letter: up to three bytes of it are left out.
                if (cut) { int back = 0; while (back < 3 && b.Length > back && (b[^(back + 1)] & 0xC0) == 0x80) back++; if (b.Length > back && b[^(back + 1)] >= 0xC0) b = b[..^(back + 1)]; }
                try { text = new UTF8Encoding(false, throwOnInvalidBytes: true).GetString(b); }
                catch (DecoderFallbackException) { text = Encoding.Latin1.GetString(b); }
            }
            return cut ? text + "\n\n…" : text;
        });

        private static Page Text(string text, FileInfo info)
        {
            var room = Room();
            var box = new TextBox
            {
                Text = text, IsReadOnly = true, Focusable = false, BorderThickness = new Thickness(0), Background = Brushes.Transparent,
                Foreground = Res<Brush>("AB.Foreground"), FontFamily = Res<FontFamily>("AB.MonoFont"), FontSize = 13, TextWrapping = TextWrapping.Wrap,
                Padding = new Thickness(18, 4, 18, 16), VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            };
            int lines = text.AsSpan(0, Math.Min(text.Length, 6000)).Count('\n') + 1;
            return new Page(box, new Size(Math.Min(room.Width, 820), Math.Clamp(lines * 15.5 + 34, 200, Math.Min(room.Height, 560))), Bytes(info.Length));
        }

        // ---------------------------------------------------------------- anything else

        private static async Task<Page> Other(string path)
        {
            var (img, kind, what, changed) = await Task.Run(() =>
            {
                string size;
                if (Directory.Exists(path))
                {
                    int n = 0;
                    try { n = Directory.EnumerateFileSystemEntries(path).Take(10_000).Count(); } catch { }
                    size = n == 1 ? Words.T("1 item") : n == 10_000 ? Words.T("10,000 items or more") : Words.T("{0} items", $"{n:N0}");
                }
                else size = Bytes(new FileInfo(path).Length);
                return (Thumbnail(path, 256), Kind(path), size, File.GetLastWriteTime(path));
            });
            var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(26, 0, 0, 0), MaxWidth = 270 };
            words.Children.Add(new TextBlock { Style = Res<Style>("AB.Text"), FontSize = 17, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap, Text = Path.GetFileName(path.TrimEnd('\\')) is { Length: > 0 } n ? n : path });
            foreach (var line in new[] { kind, what, Words.T("Changed {0}", $"{changed:d MMM yyyy, HH:mm}") })
                if (line.Length > 0) words.Children.Add(new TextBlock { Style = Res<Style>("AB.Text.Caption"), Text = line, Margin = new Thickness(0, 6, 0, 0) });
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            if (img != null) row.Children.Add(new Image { Source = img, MaxWidth = 190, MaxHeight = 190, Stretch = Stretch.Uniform });
            row.Children.Add(words);
            return new Page(row, new Size(580, 250), "");
        }

        private static string Bytes(long n) => n < 1000 ? Words.T("{0} bytes", n) : n < 1_000_000 ? $"{n / 1000.0:0} KB" : n < 1_000_000_000 ? $"{n / 1e6:0.0} MB" : $"{n / 1e9:0.00} GB";

        private static string Kind(string path)
        {
            var i = new SHFILEINFO();
            return SHGetFileInfo(path, 0, ref i, (uint)Marshal.SizeOf<SHFILEINFO>(), 0x400) != IntPtr.Zero ? i.szTypeName ?? "" : "";
        }

        /// <summary>What Explorer shows for it: a thumbnail or its icon, with transparency.</summary>
        private static BitmapSource? Thumbnail(string path, int px)
        {
            IntPtr bmp = IntPtr.Zero, dc = IntPtr.Zero;
            try
            {
                var iid = typeof(IShellItemImageFactory).GUID;
                SHCreateItemFromParsingName(path, IntPtr.Zero, ref iid, out var f);
                if (f.GetImage(new SIZE { cx = px, cy = px }, 1 /* may be bigger */, out bmp) != 0 || bmp == IntPtr.Zero) return null;
                var o = new BITMAP();
                GetObject(bmp, Marshal.SizeOf<BITMAP>(), ref o);
                var head = new BITMAPINFOHEADER { biSize = 40, biWidth = o.bmWidth, biHeight = -o.bmHeight, biPlanes = 1, biBitCount = 32 };
                var bits = new byte[o.bmWidth * o.bmHeight * 4];
                dc = CreateCompatibleDC(IntPtr.Zero);
                if (GetDIBits(dc, bmp, 0, (uint)o.bmHeight, bits, ref head, 0) == 0) return null;
                bool alpha = false;
                for (int i = 3; i < bits.Length && !alpha; i += 4) alpha = bits[i] != 0;
                var s = BitmapSource.Create(o.bmWidth, o.bmHeight, 96, 96, alpha ? PixelFormats.Pbgra32 : PixelFormats.Bgr32, null, bits, o.bmWidth * 4);
                s.Freeze();
                return s;
            }
            catch (Exception ex) { Log.Info("preview: no thumbnail: " + ex.Message); return null; }
            finally { if (dc != IntPtr.Zero) DeleteDC(dc); if (bmp != IntPtr.Zero) DeleteObject(bmp); }
        }

        [ComImport, Guid("BCC18B79-BA16-442F-80C4-8A59C30C463B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        private interface IShellItemImageFactory { [PreserveSig] int GetImage(SIZE size, int flags, out IntPtr bitmap); }
        [StructLayout(LayoutKind.Sequential)] private struct SIZE { public int cx, cy; }
        [StructLayout(LayoutKind.Sequential)] private struct BITMAP { public int bmType, bmWidth, bmHeight, bmWidthBytes; public short bmPlanes, bmBitsPixel; public IntPtr bmBits; }
        [StructLayout(LayoutKind.Sequential)] private struct BITMAPINFOHEADER { public int biSize, biWidth, biHeight; public short biPlanes, biBitCount; public int biCompression, biSizeImage, biXPelsPerMeter, biYPelsPerMeter, biClrUsed, biClrImportant; }
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct SHFILEINFO { public IntPtr hIcon; public int iIcon; public uint dwAttributes; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string szDisplayName; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 80)] public string szTypeName; }
        [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)] private static extern void SHCreateItemFromParsingName(string path, IntPtr ctx, ref Guid iid, out IShellItemImageFactory item);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern IntPtr SHGetFileInfo(string path, uint attrs, ref SHFILEINFO info, uint size, uint flags);
        [DllImport("gdi32.dll", EntryPoint = "GetObjectW")] private static extern int GetObject(IntPtr h, int size, ref BITMAP b);
        [DllImport("gdi32.dll")] private static extern int GetDIBits(IntPtr dc, IntPtr bmp, uint start, uint lines, byte[] bits, ref BITMAPINFOHEADER head, uint usage);
        [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleDC(IntPtr dc);
        [DllImport("gdi32.dll")] private static extern bool DeleteDC(IntPtr dc);
        [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr h);
        [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] private static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
        [DllImport("user32.dll", EntryPoint = "SetWindowLongPtrW")] private static extern IntPtr SetWindowLongPtr(IntPtr h, int i, IntPtr v);
        [DllImport("dwmapi.dll")] private static extern int DwmSetWindowAttribute(IntPtr h, int attr, ref int value, int size);
    }
}
