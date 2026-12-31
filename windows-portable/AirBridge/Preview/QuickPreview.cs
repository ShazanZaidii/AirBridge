using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows;
using System.Windows.Threading;
using AirBridge.Net;

namespace AirBridge.Preview
{
    /// <summary>
    /// Space in File Explorer or on the desktop shows the selected file, as on a Mac. Explorer keeps the keyboard: the arrow
    /// keys go on choosing files there and the preview follows, Space or Esc closes it. The key itself is never kept from
    /// Explorer, and nothing happens while a name is typed, renamed or searched for. Works the same when the key comes from
    /// another device's keyboard.
    /// </summary>
    internal static class QuickPreview
    {
        private const int Space = 0x20, Escape = 0x1B;
        private static long _typedAt = long.MinValue / 2;
        private static bool _held;
        private static volatile bool _open;
        private static Dispatcher? _worker; // the shell answers here, so a slow folder never holds up the keyboard or a window
        private static DispatcherTimer? _follow;
        private static string? _shown;
        private static QuickPreviewWindow? _window; // UI thread

        /// <summary>Every key that stays on this PC, from the keyboard hook: must return at once.</summary>
        public static void Key(int vk, bool up)
        {
            if (vk == Space)
            {
                if (up) { _held = false; return; }
                if (_held) return;
                _held = true;
                if (!UiSettings.SpacePreview) return;
                long now = Environment.TickCount64;
                if (now - _typedAt < 900) { _typedAt = now; return; } // a name is being typed to jump to it
                if (Down(0x10) || Down(0x11) || Down(0x12) || Down(0x5B) || Down(0x5C)) return;
                Worker().BeginInvoke(new Action(Toggle));
            }
            else if (up) return;
            else if (vk == Escape) { if (_open) Worker().BeginInvoke(new Action(Close)); }
            else if (vk is >= 0x30 and <= 0x5A or >= 0x60 and <= 0x6F or >= 0xBA and <= 0xDF) _typedAt = Environment.TickCount64;
        }

        private static bool Down(int vk) => (NativeMethods.GetAsyncKeyState(vk) & 0x8000) != 0;

        private static Dispatcher Worker()
        {
            if (_worker != null) return _worker;
            using var ready = new ManualResetEventSlim();
            var t = new Thread(() => { _worker = Dispatcher.CurrentDispatcher; ready.Set(); Dispatcher.Run(); }) { IsBackground = true, Name = "preview" };
            t.SetApartmentState(ApartmentState.STA);
            t.Start();
            ready.Wait();
            return _worker!;
        }

        private static void Toggle()
        {
            if (_open) { Close(); return; }
            var path = Selected(out _);
            if (path == null) return;
            _open = true;
            Show(path);
            _follow ??= new DispatcherTimer(TimeSpan.FromMilliseconds(150), DispatcherPriority.Background, (_, _) => Follow(), Dispatcher.CurrentDispatcher);
            _follow.Start();
        }

        private static void Follow()
        {
            if (!_open) { _follow?.Stop(); return; }
            var path = Selected(out bool explorer);
            if (!explorer) Close();
            else if (path != null && path != _shown) Show(path);
        }

        private static void Show(string path)
        {
            _shown = path;
            Application.Current?.Dispatcher.BeginInvoke(new Action(() =>
            {
                if (!_open) return;
                if (_window == null)
                {
                    _window = new QuickPreviewWindow();
                    _window.Closed += (_, _) => { _window = null; _open = false; };
                }
                _window.Present(path);
            }));
        }

        private static void Close()
        {
            _open = false;
            _shown = null;
            _follow?.Stop();
            Application.Current?.Dispatcher.BeginInvoke(new Action(() => _window?.Close()));
        }

        // ---------------------------------------------------------------- what is selected

        /// <summary>The file or folder selected in the Explorer window (or desktop) in front, while its list has the keyboard.</summary>
        private static string? Selected(out bool explorer)
        {
            explorer = false;
            try
            {
                var front = GetForegroundWindow();
                string cls = ClassOf(front);
                bool desktop = cls is "Progman" or "WorkerW";
                if (!desktop && cls != "CabinetWClass") return null;
                explorer = true;
                var gui = new GUITHREADINFO { cbSize = Marshal.SizeOf<GUITHREADINFO>() };
                if (!GetGUIThreadInfo(GetWindowThreadProcessId(front, IntPtr.Zero), ref gui)) return null;
                // The list itself; not the address bar, the search box, the folder tree or the box a name is changed in.
                if (ClassOf(gui.hwndFocus) is not ("DirectUIHWND" or "SysListView32" or "SHELLDLL_DefView")) return null;
                dynamic? view = desktop ? DesktopView() : ActiveTab(front);
                if (view == null) return null;
                dynamic doc = view.Document;
                dynamic items = doc.SelectedItems();
                int n = items.Count;
                if (n == 0) return null;
                string? path = n == 1 ? items.Item(0).Path : doc.FocusedItem?.Path ?? items.Item(0).Path;
                return !string.IsNullOrEmpty(path) && (System.IO.File.Exists(path) || System.IO.Directory.Exists(path)) ? path : null;
            }
            catch (Exception ex)
            {
                Log.Info("preview: Explorer didn't say what is selected: " + ex.Message);
                return null;
            }
        }

        private static dynamic ShellWindows() => Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("9BA05972-F6A8-11CF-A442-00A0C90A8F39"))!)!;

        private static dynamic? ActiveTab(IntPtr front)
        {
            dynamic all = ShellWindows();
            IntPtr tab = FindWindowEx(front, IntPtr.Zero, "ShellTabWindowClass", null); // Windows 11: the tab in front is the first
            dynamic? only = null;
            int n = all.Count;
            for (int i = 0; i < n; i++)
            {
                dynamic? w = all.Item(i);
                if (w == null || (long)w.HWND != (long)front) continue;
                if (tab == IntPtr.Zero) return w;
                only = w;
                try
                {
                    var service = new Guid("4C96BE40-915C-11CF-99D3-00AA004AE837"); // SID_STopLevelBrowser
                    var browser = new Guid("000214E2-0000-0000-C000-000000000046"); // IShellBrowser
                    ((IServiceProvider)w).QueryService(ref service, ref browser, out object b);
                    ((IOleWindow)b).GetWindow(out IntPtr h);
                    if (h == tab) return w;
                }
                catch { }
            }
            return tab == IntPtr.Zero ? null : only;
        }

        private static dynamic? DesktopView()
        {
            dynamic all = ShellWindows();
            object here = 0, nothing = null!;
            int hwnd = 0;
            return all.FindWindowSW(ref here, ref nothing, 8 /* desktop */, ref hwnd, 1 /* as an object */);
        }

        private static string ClassOf(IntPtr h)
        {
            if (h == IntPtr.Zero) return "";
            var s = new StringBuilder(64);
            return GetClassName(h, s, s.Capacity) > 0 ? s.ToString() : "";
        }

        [ComImport, Guid("6D5140C1-7436-11CE-8034-00AA006009FA"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        private interface IServiceProvider { void QueryService(ref Guid service, ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object found); }

        [ComImport, Guid("00000114-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        private interface IOleWindow { void GetWindow(out IntPtr hwnd); void ContextSensitiveHelp(bool enter); }

        [StructLayout(LayoutKind.Sequential)]
        private struct GUITHREADINFO
        {
            public int cbSize, flags;
            public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
            public int left, top, right, bottom;
        }

        [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, IntPtr pid);
        [DllImport("user32.dll")] private static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr hwnd, StringBuilder name, int max);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string? title);
    }
}
