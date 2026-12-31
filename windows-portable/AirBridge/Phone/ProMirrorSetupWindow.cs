using System;
using System.Linq;
using System.Text.Json.Nodes;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace AirBridge.Phone
{
    /// <summary>
    /// Setting up Pro mirroring for one phone (docs/protocol.md 8.9), like the Mac's: adb on this PC (or downloaded), the
    /// phone's Wireless debugging with "Pair device with pairing code" open, the 6 digits, pairing, connecting. After that,
    /// showing the phone uses Pro mirroring whenever Wireless debugging is on.
    /// </summary>
    internal sealed class ProMirrorSetupWindow : Window
    {
        private readonly string _peer, _name;
        private readonly string? _ip;
        private readonly TextBlock _step = new() { FontSize = 13, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 10) };
        private readonly TextBlock _error = new() { FontSize = 12, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 10), Foreground = new SolidColorBrush(Color.FromRgb(0xFF, 0x9F, 0x9F)) };
        private readonly TextBox _code = new() { FontSize = 18, Width = 150, MaxLength = 7, Padding = new Thickness(6, 3, 6, 3) };
        private readonly Button _pair = new() { Content = Words.T("Pair"), Padding = new Thickness(16, 5, 16, 5), Margin = new Thickness(8, 0, 0, 0), IsDefault = true };
        private readonly Button _download = new() { Content = Words.T("Download platform-tools"), Padding = new Thickness(14, 5, 14, 5), Margin = new Thickness(0, 0, 0, 10) };
        private readonly StackPanel _codeRow = new() { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 12) };
        private readonly Button _close = new() { Content = Words.T("Cancel"), Padding = new Thickness(18, 6, 18, 6), HorizontalAlignment = HorizontalAlignment.Right };
        private readonly DispatcherTimer _poll = new() { Interval = TimeSpan.FromMilliseconds(1200) };
        private Scrcpy.Service? _pairing;
        private bool _busy, _done;

        public static void Open(string peer, string name, string? ip)
        {
            var w = new ProMirrorSetupWindow(peer, name, ip);
            w.Show();
            w.Activate();
        }

        private ProMirrorSetupWindow(string peer, string name, string? ip)
        {
            _peer = peer; _name = name; _ip = ip;
            Title = Words.T("Set Up Pro Mirroring");
            Width = 640; SizeToContent = SizeToContent.Height; MaxHeight = SystemParameters.WorkArea.Height - 24;
            UiKit.Dark(this);
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            ResizeMode = ResizeMode.NoResize;
            Background = new SolidColorBrush(Color.FromRgb(0x1C, 0x1C, 0x1E));
            Foreground = Brushes.White;
            var muted = new SolidColorBrush(Color.FromArgb(0xB3, 0xFF, 0xFF, 0xFF));
            var root = new StackPanel { Margin = new Thickness(24) };
            root.Children.Add(new TextBlock { Text = (Words.T("Pro mirroring for") + " ") + name, FontSize = 20, FontWeight = FontWeights.SemiBold });
            root.Children.Add(new TextBlock { Foreground = muted, FontSize = 12.5, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 4, 0, 16),
                Text = Words.T("Shows and controls the phone through its own Wireless debugging: no prompt each time and nothing shown on the phone. Set it up once.") });
            root.Children.Add(_step);
            root.Children.Add(_error);
            _codeRow.Children.Add(_code);
            _codeRow.Children.Add(_pair);
            root.Children.Add(_codeRow);
            root.Children.Add(_download);
            root.Children.Add(_close);
            Content = root;

            _pair.Click += async (_, _) => await Pair();
            _download.Click += async (_, _) =>
            {
                _busy = true; _download.IsEnabled = false;
                Show(Words.T("Downloading Android platform-tools from Google…"), "");
                bool ok = await ProMirror.DownloadPlatformTools();
                _busy = false; _download.IsEnabled = true;
                if (!ok) Show(_step.Text, Words.T("The download didn't work. Install Android SDK platform-tools, then try again."));
            };
            _close.Click += (_, _) => Close();
            Closed += (_, _) => _poll.Stop();
            _poll.Tick += async (_, _) => await Poll();
            // Developer options at the Wireless debugging row on the phone, when its app can (8.9).
            PeerBus.Send(peer, new JsonObject { ["t"] = "adb_wifi", ["op"] = "open" });
            Refresh();
            _poll.Start();
        }

        private void Show(string step, string error)
        {
            _step.Text = step;
            _error.Text = error;
            _error.Visibility = error.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            Refresh();
        }

        private void Refresh()
        {
            bool adb = ProMirror.Adb != null;
            _download.Visibility = !adb && !_busy && !_done ? Visibility.Visible : Visibility.Collapsed;
            _codeRow.Visibility = _pairing != null && !_busy && !_done ? Visibility.Visible : Visibility.Collapsed;
            _close.Content = _done ? Words.T("Done") : Words.T("Cancel");
            if (_codeRow.Visibility == Visibility.Visible) _code.Focus();
        }

        private async Task Poll()
        {
            if (_busy || _done) return;
            if (ProMirror.Adb == null)
            {
                Show(Words.T("Pro mirroring uses adb (Android's debugging tool). Install Android SDK platform-tools, or let AirBridge download them from Google."), _error.Text);
                return;
            }
            if (_pairing != null) return;
            _busy = true;
            var list = (await ProMirror.Services()).Where(s => s.Pairing).ToList();
            _busy = false;
            _pairing = Scrcpy.Match(list, null, _ip, allowSingle: true);
            if (_pairing != null) Show(Words.T("Enter the 6-digit Wi-Fi pairing code {0} shows.", _name), "");
            else Show(Words.T("On {0}: Settings › Developer options › Wireless debugging: turn it on, then tap \"Pair device with pairing code\". (No Developer options? Tap Build number in About phone 7 times.)", _name), _error.Text);
        }

        private async Task Pair()
        {
            if (_pairing is not Scrcpy.Service svc || _busy) return;
            if (Scrcpy.NormalizeCode(_code.Text) is not string code) { Show(_step.Text, Words.T("That isn't a 6-digit code.")); return; }
            _busy = true;
            Show(Words.T("Pairing…"), "");
            var (ok, guidOrWhy) = Scrcpy.ParsePair((await ProMirror.Run(20, "pair", Scrcpy.HostPort(svc.Host, svc.Port), code)).Text);
            if (!ok)
            {
                _busy = false;
                if (guidOrWhy != "wrong code") _pairing = null;
                Show(_pairing != null ? Words.T("Enter the 6-digit Wi-Fi pairing code {0} shows.", _name) : _step.Text,
                    guidOrWhy == "wrong code" ? Words.T("That code didn't work. Check the 6 digits on the phone and enter them again.") : Words.T("Pairing didn't finish ({0}). Open the pairing code again on the phone and retry.", guidOrWhy));
                return;
            }
            ProMirror.Save(_peer, new ProMirror.Record { Name = _name, Serial = guidOrWhy is string g ? Scrcpy.SerialOf(g) : null, Host = svc.Host, Enabled = true });
            Show(Words.T("Paired. Connecting…"), "");
            string? why = null;
            for (int i = 0; i < 6; i++)
            {
                (string? serial, why) = await ProMirror.Connect(_peer, svc.Host);
                if (serial != null) { why = null; break; }
                await Task.Delay(1000);
            }
            _busy = false;
            if (why != null) { Show(Words.T("Paired, but connecting didn't work yet."), why); return; }
            _done = true;
            Show(Words.T("Pro mirroring is set up. Showing {0} now uses it whenever Wireless debugging is on.", _name), "");
        }
    }
}
