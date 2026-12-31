using System;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using AirBridge.Net;

namespace AirBridge.Phone
{
    internal static class Ui
    {
        public static Brush Res(string key, Brush fallback) =>
            Application.Current?.TryFindResource(key) as Brush ?? fallback;

        public static Style? Style(string key) => Application.Current?.TryFindResource(key) as Style;

        public static TextBlock Text(string s, string style = "AB.Text", double? size = null, FontWeight? weight = null)
        {
            var t = new TextBlock { Text = s, TextWrapping = TextWrapping.Wrap, Style = Style(style) };
            if (size is double sz) t.FontSize = sz;
            if (weight is FontWeight w) t.FontWeight = w;
            return t;
        }

        public static Button Button(string label, string style, Action onClick, string? automation = null)
        {
            var b = new Button { Content = label, Style = Style(style), Margin = new Thickness(0, 0, 6, 0), Padding = new Thickness(10, 4, 10, 4) };
            System.Windows.Automation.AutomationProperties.SetName(b, automation ?? label);
            b.Click += (_, _) => onClick();
            return b;
        }

        public static string Ago(DateTimeOffset t)
        {
            var d = DateTimeOffset.Now - t;
            if (d.TotalMinutes < 1) return Words.T("now");
            if (d.TotalHours < 1) return Words.T("{0} min", (int)d.TotalMinutes);
            if (d.TotalDays < 1) return $"{(int)d.TotalHours} h";
            return t.LocalDateTime.ToString("d MMM");
        }
    }

    /// <summary>
    /// The Notifications panel: a phone-sized panel that opens from the tray, above the notification area, and closes as
    /// soon as you click anywhere else. The phone's whole shade in its own order (a Silent section for VPN, USB, music
    /// and other quiet ones), a device picker when several devices send notifications, swipe sideways (two fingers or a
    /// mouse drag) to clear here and on the phone, Show more on long ones, and a click opens the app in the mirror window.
    /// </summary>
    public sealed class PhoneNotifsWindow : Window
    {
        [System.Runtime.InteropServices.DllImport("dwmapi.dll")] private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);

        private const int WM_MOUSEHWHEEL = 0x020E;
        /// <summary>A Pixel 9 Pro's screen in DIPs; the panel is that big where the screen allows.</summary>
        private const double PhoneW = 412, PhoneH = 915;

        private static PhoneNotifsWindow? _open;
        private static DateTime _closedAt = DateTime.MinValue;

        private readonly StackPanel _body = new();
        private readonly ScrollViewer _scroll;
        private readonly TextBlock _subtitle = Ui.Text("", "AB.Text.Caption");
        private readonly Button _clearAll;
        private readonly HashSet<string> _expandedRows = new(), _expandedGroups = new();
        private readonly Dictionary<string, FrameworkElement> _rows = new();
        private readonly SwipeTracker _swipe = new();
        private readonly System.Windows.Threading.DispatcherTimer _swipeTimer = new() { Interval = TimeSpan.FromMilliseconds(40) };
        private string? _replyingId;
        private bool _blockedOpen;
        private bool _rebuildPending;
        /// <summary>Transfer cards swiped to the background, refreshed every second while the panel is open.</summary>
        private readonly StackPanel _background = new();
        private readonly System.Windows.Threading.DispatcherTimer _backgroundTick = new() { Interval = TimeSpan.FromSeconds(1) };
        // Mouse drag on a row.
        private Point? _pressAt;
        private string? _pressId;
        private bool _dragging;

        /// <summary>Opens the panel (UI thread), or brings it forward. A click on the tray right after it closed doesn't reopen it.</summary>
        public static void ShowWindow()
        {
            PhoneNotifHub.Unseen = 0;
            if (_open != null) { _open.Activate(); return; }
            if (DateTime.UtcNow - _closedAt < TimeSpan.FromMilliseconds(300)) return;
            _open = new PhoneNotifsWindow();
            _open.Show();
            _open.Activate();
        }

        public static void Toggle()
        {
            if (_open != null) _open.Close(); else ShowWindow();
        }

        public static void CloseIfOpen() => _open?.Close();

        private PhoneNotifsWindow()
        {
            Title = Words.T("Notifications");
            WindowStyle = WindowStyle.None;
            ResizeMode = ResizeMode.NoResize;
            ShowInTaskbar = false;
            Topmost = true;
            UseLayoutRounding = true;
            Background = Ui.Res("AB.Background", Brushes.Black);
            var wa = SystemParameters.WorkArea;
            Width = Math.Min(PhoneW, wa.Width - 20);
            Height = Math.Min(PhoneH, wa.Height - 20);
            Left = wa.Right - Width - 10;
            Top = wa.Bottom - Height - 10;

            _clearAll = Ui.Button(Words.T("Clear all"), "AB.Button.Ghost", ClearAll);
            _clearAll.Margin = new Thickness(0);
            _clearAll.ToolTip = Words.T("Clear every notification here and on the phone");
            var title = new StackPanel();
            title.Children.Add(Ui.Text(Words.T("Notifications"), "AB.Text", 22, FontWeights.SemiBold));
            _subtitle.Margin = new Thickness(0, 2, 0, 0);
            title.Children.Add(_subtitle);
            var header = new DockPanel { Margin = new Thickness(16, 18, 16, 10), LastChildFill = true };
            DockPanel.SetDock(_clearAll, Dock.Right);
            _clearAll.VerticalAlignment = VerticalAlignment.Bottom;
            header.Children.Add(_clearAll);
            header.Children.Add(title);

            _body.Margin = new Thickness(12, 0, 12, 16);
            _scroll = new ScrollViewer { Content = _body, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Style = Ui.Style("AB.ScrollViewer") };
            var root = new DockPanel();
            DockPanel.SetDock(header, Dock.Top);
            root.Children.Add(header);
            root.Children.Add(_scroll);
            Content = new Border { BorderBrush = Ui.Res("AB.Secondary", Brushes.DimGray), BorderThickness = new Thickness(1), Child = root };

            SourceInitialized += (_, _) =>
            {
                var hwnd = new System.Windows.Interop.WindowInteropHelper(this).Handle;
                try { int round = 2; DwmSetWindowAttribute(hwnd, 33, ref round, sizeof(int)); } catch { } // rounded on Windows 11
                System.Windows.Interop.HwndSource.FromHwnd(hwnd)?.AddHook(Hook);
            };
            // Gone as soon as something else is clicked, like the tray menu. A menu opened from here keeps it.
            Deactivated += (_, _) => Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() =>
            {
                if (!IsActive && OwnedWindows.Count == 0 && !(ContextMenuService.GetContextMenu(this)?.IsOpen ?? false)) Close();
            }));
            PreviewKeyDown += (_, e) => { if (e.Key == Key.Escape && _replyingId == null) { Close(); e.Handled = true; } };

            Action onChange = () => ScheduleRebuild();
            PhoneNotifHub.Changed += onChange;
            AirBridge.Drop.TransferHud.CardsChanged += onChange;
            CallWindow.BackgroundChanged += onChange;
            _backgroundTick.Tick += (_, _) => FillBackground();
            _backgroundTick.Start();
            _swipeTimer.Tick += (_, _) => { var o = _swipe.Tick(DateTime.UtcNow); if (o != SwipeTracker.Outcome.None) Finish(o); };
            Closed += (_, _) =>
            {
                PhoneNotifHub.Changed -= onChange;
                AirBridge.Drop.TransferHud.CardsChanged -= onChange;
                CallWindow.BackgroundChanged -= onChange;
                _backgroundTick.Stop();
                _swipeTimer.Stop();
                PhoneNotifHub.ClearError();
                _open = null;
                _closedAt = DateTime.UtcNow;
            };
            Activated += (_, _) => PhoneNotifHub.Unseen = 0;
            PreviewMouseMove += OnMouseMove;
            PreviewMouseLeftButtonUp += OnMouseUp;
            Rebuild();
        }

        /// <summary>Several changes in a burst (a phone's resync) rebuild once; never in the middle of a swipe.</summary>
        private void ScheduleRebuild()
        {
            if (_rebuildPending) return;
            _rebuildPending = true;
            Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() =>
            {
                _rebuildPending = false;
                if (_swipe.Active || _dragging) { ScheduleRebuild(); return; }
                Rebuild();
            }));
        }

        private string? Device
        {
            get
            {
                var d = PhoneSettings.FocusDevice;
                return d != null && PhoneNotifHub.Store.Devices.Contains(d) ? d : null;
            }
        }

        private void ClearAll()
        {
            var d = Device;
            foreach (var g in PhoneNotifHub.Store.Groups(false, d).Concat(PhoneNotifHub.Store.Groups(true, d)).ToList())
                if (PhoneNotifHub.IsConnected(g.PhoneId)) PhoneNotifHub.DismissAll(g);
        }

        // ---- building

        private void Rebuild()
        {
            double offset = _scroll.VerticalOffset;
            _body.Children.Clear();
            _rows.Clear();
            var store = PhoneNotifHub.Store;
            var devices = store.Devices;
            string? device = Device;
            var main = store.Groups(false, device);
            var silent = store.Groups(true, device);
            bool several = device == null && devices.Count > 1;

            int news = main.Concat(silent).SelectMany(g => g.Items).Count(n => !n.IsStatus);
            _subtitle.Text = device != null
                ? (news == 0 ? PhoneNotifHub.PhoneName(device) : Words.T("{0} from {1}", news, PhoneNotifHub.PhoneName(device)))
                : news == 0
                    ? (PhoneNotifHub.SourcePhones().Count == 0 ? Words.T("No phone connected") : "From " + string.Join(", ", PhoneNotifHub.SourcePhones().Select(p => p.Name)))
                    : Words.T("{0} from {1}", news, string.Join(", ", devices.Select(PhoneNotifHub.PhoneName).OrderBy(x => x)));
            _clearAll.Visibility = main.Concat(silent).Any(g => PhoneNotifHub.IsConnected(g.PhoneId) && g.Items.Any(n => n.CanClear)) ? Visibility.Visible : Visibility.Collapsed;

            if (devices.Count > 1 || PhoneNotifHub.SourcePhones().Count > 1) _body.Children.Add(DevicePicker(devices, device));
            Notices();
            _body.Children.Add(_background);
            FillBackground();

            if (main.Count == 0 && silent.Count == 0) _body.Children.Add(Empty());
            foreach (var g in main) _body.Children.Add(GroupCard(g, several));
            if (silent.Count > 0)
            {
                var eyebrow = Ui.Text(Words.T("SILENT"), "AB.Text.Caption", 11, FontWeights.SemiBold);
                eyebrow.Margin = new Thickness(4, main.Count > 0 ? 8 : 0, 0, 8);
                _body.Children.Add(eyebrow);
                foreach (var g in silent) _body.Children.Add(GroupCard(g, several));
            }
            var blocked = BlockedSection();
            if (blocked != null) _body.Children.Add(blocked);
            _scroll.UpdateLayout();
            _scroll.ScrollToVerticalOffset(offset);
        }

        private static Border Card(UIElement child, Thickness? padding = null) => new()
        {
            Background = Ui.Res("AB.Muted", Brushes.DimGray), BorderBrush = new SolidColorBrush(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)),
            BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(16), Margin = new Thickness(0, 0, 0, 10),
            Padding = padding ?? new Thickness(0), Child = child,
        };

        private UIElement DevicePicker(IReadOnlyList<string> devices, string? selected)
        {
            var row = new WrapPanel { Margin = new Thickness(0, 0, 0, 10) };
            row.Children.Add(Chip(Words.T("Every device together"), null, selected == null, true));
            var ids = devices.Union(PhoneNotifHub.SourcePhones().Select(p => p.Id)).Distinct();
            foreach (var id in ids) row.Children.Add(Chip(PhoneNotifHub.PhoneName(id), id, selected == id, PhoneNotifHub.IsConnected(id)));
            return row;
        }

        private UIElement Chip(string title, string? id, bool on, bool connected)
        {
            var text = new TextBlock
            {
                Text = connected || id == null ? title : title + " · offline", FontSize = 12, FontWeight = on ? FontWeights.SemiBold : FontWeights.Normal,
                Foreground = on ? Ui.Res("AB.Background", Brushes.Black) : Ui.Res("AB.MutedForeground", Brushes.Gray),
            };
            var chip = new Border
            {
                Child = text, CornerRadius = new CornerRadius(14), Padding = new Thickness(11, 5, 11, 6), Margin = new Thickness(0, 0, 6, 6),
                Background = on ? Ui.Res("AB.Foreground", Brushes.White) : Ui.Res("AB.Muted", Brushes.DimGray),
                BorderBrush = Ui.Res("AB.Secondary", Brushes.Gray), BorderThickness = new Thickness(on ? 0 : 1), Cursor = Cursors.Hand,
                ToolTip = id == null ? Words.T("Every device together") : connected ? Words.T("Only {0}", title) : Words.T("{0} (not connected)", title),
            };
            System.Windows.Automation.AutomationProperties.SetName(chip, title);
            chip.MouseLeftButtonUp += (_, e) => { PhoneSettings.FocusDevice = id; e.Handled = true; Rebuild(); };
            return chip;
        }

        private void Notices()
        {
            void Add(string text, string? action = null, Action? onAction = null)
            {
                var dock = new DockPanel();
                if (action != null && onAction != null)
                {
                    var b = Ui.Button(action, "AB.Button.Ghost", onAction);
                    b.Margin = new Thickness(8, 0, 0, 0);
                    DockPanel.SetDock(b, Dock.Right);
                    dock.Children.Add(b);
                }
                var t = Ui.Text(text, "AB.Text.Caption");
                t.VerticalAlignment = VerticalAlignment.Center;
                dock.Children.Add(t);
                _body.Children.Add(Card(dock, new Thickness(14, 10, 10, 10)));
            }
            foreach (var p in PhoneNotifHub.SourcePhones())
                if (PhoneNotifHub.States.TryGetValue(p.Id, out var st) && !st.Notifs)
                    Add(st.Why == "no_access"
                        ? Words.T("Allow notification access for AirBridge on {0} to see its notifications here.", p.Name)
                        : Words.T("Turn on “Show phone notifications on your computers” in AirBridge on {0}.", p.Name));
            if (!PhoneSettings.ShowNotifs) Add(Words.T("Phone notifications are turned off on this PC (tray menu)."));
            else if (PhoneToasts.DoNotDisturb)
                Add(Words.T("Do Not Disturb is on in Windows, so new notifications arrive without a banner."), Words.T("Change"), () =>
                {
                    try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("ms-settings:notifications") { UseShellExecute = true }); } catch { }
                });
            if (PhoneNotifHub.LastError is string err) Add(err, Words.T("Dismiss"), () => { PhoneNotifHub.ClearError(); Rebuild(); });
        }

        /// <summary>
        /// "In the background": transfer cards swiped away, still going; a click brings one back on screen.
        /// </summary>
        private void FillBackground()
        {
            var cards = AirBridge.Drop.TransferHud.Backgrounded;
            var calls = CallWindow.Backgrounded;
            _background.Children.Clear();
            if (cards.Count == 0 && calls.Count == 0) return;
            var stack = new StackPanel();
            var eyebrow = Ui.Text(Words.T("IN THE BACKGROUND"), "AB.Text.Caption", 11, FontWeights.SemiBold);
            eyebrow.Margin = new Thickness(14, 12, 14, 6);
            stack.Children.Add(eyebrow);
            foreach (var call in calls)
            {
                stack.Children.Add(new Border { Height = 1, Background = new SolidColorBrush(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)) });
                string state = call.State switch
                {
                    PhoneCallState.Ringing => Words.T("Ringing"),
                    PhoneCallState.Held => Words.T("On hold"),
                    _ when call.Since is DateTimeOffset since => CallerText.Duration(DateTimeOffset.Now - since),
                    _ => Words.T("On a call"),
                };
                var row = new StackPanel { Margin = new Thickness(14, 9, 14, 9) };
                var title = Ui.Text(call.Caller, "AB.Text", 12.5, FontWeights.Medium);
                title.TextWrapping = TextWrapping.NoWrap; title.TextTrimming = TextTrimming.CharacterEllipsis;
                row.Children.Add(title);
                row.Children.Add(Faint($"{state} · {PhoneNotifHub.PhoneName(call.PhoneId)}"));
                var hit = new Border { Background = Brushes.Transparent, Child = row, Cursor = Cursors.Hand, ToolTip = Words.T("Show the call") };
                System.Windows.Automation.AutomationProperties.SetName(hit, Words.T("Call with {0}. Show the call", call.Caller));
                string phone = call.PhoneId;
                hit.MouseLeftButtonDown += (_, e) => e.Handled = true;
                hit.MouseLeftButtonUp += (_, e) => { e.Handled = true; CallWindow.ShowCall(phone); Close(); };
                stack.Children.Add(hit);
            }
            foreach (var c in cards)
            {
                stack.Children.Add(new Border { Height = 1, Background = new SolidColorBrush(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)) });
                var s = c.Status;
                string detail = c.Stage != AirBridge.Drop.HudStage.Transfer || s == null ? Words.T("Starting…")
                    : s.State == TransferState.Done ? AirBridge.Drop.TransferText.Finished(s)
                    : s.State == TransferState.Failed ? c.Failure ?? Words.T("Failed")
                    : s.Waiting ? Words.T("Waiting for {0} to accept…", c.PeerName)
                    : Words.T("{0}% · {1} of {2}", (int)Math.Round(s.Fraction * 100), AirBridge.Drop.TransferText.Bytes(s.Done), AirBridge.Drop.TransferText.Bytes(s.Total));
                var row = new StackPanel { Margin = new Thickness(14, 9, 14, 9) };
                var title = Ui.Text(c.Title, "AB.Text", 12.5, FontWeights.Medium);
                title.TextWrapping = TextWrapping.NoWrap; title.TextTrimming = TextTrimming.CharacterEllipsis;
                row.Children.Add(title);
                row.Children.Add(Faint($"{(c.Incoming ? "From" : "To")} {c.PeerName} · {detail}"));
                var hit = new Border { Background = Brushes.Transparent, Child = row, Cursor = Cursors.Hand, ToolTip = Words.T("Show the card again") };
                System.Windows.Automation.AutomationProperties.SetName(hit, Words.T("{0}, {1}. Show the card again", c.Title, detail));
                var card = c;
                hit.MouseLeftButtonDown += (_, e) => e.Handled = true;
                hit.MouseLeftButtonUp += (_, e) => { e.Handled = true; AirBridge.Drop.TransferHud.BringBack(card); };
                stack.Children.Add(hit);
            }
            _background.Children.Add(Card(stack));
        }

        private UIElement Empty()
        {
            var s = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(24, 70, 24, 70) };
            var bell = new TextBlock { Text = "", FontFamily = (FontFamily)Application.Current.FindResource("AB.Icons"), FontSize = 26, HorizontalAlignment = HorizontalAlignment.Center, Foreground = Ui.Res("AB.MutedForeground", Brushes.Gray) };
            s.Children.Add(bell);
            var head = Ui.Text(Words.T("You're all caught up"), "AB.Text", 15, FontWeights.SemiBold);
            head.TextAlignment = TextAlignment.Center; head.Margin = new Thickness(0, 10, 0, 4);
            s.Children.Add(head);
            var sub = Ui.Text(PhoneNotifHub.SourcePhones().Count == 0
                ? Words.T("Connect your phone and turn on notifications in AirBridge on the phone.")
                : Words.T("New notifications from your phone show up here."), "AB.Text.Caption");
            sub.TextAlignment = TextAlignment.Center; sub.MaxWidth = 280;
            s.Children.Add(sub);
            return Card(s);
        }

        private UIElement GroupCard(PhoneNotifStore.Group g, bool showPhone)
        {
            bool connected = PhoneNotifHub.IsConnected(g.PhoneId);
            bool expanded = _expandedGroups.Contains(g.Id);
            var stack = new StackPanel();
            var head = new DockPanel { Margin = new Thickness(14, 12, 10, 4) };
            if (connected && g.Items.Any(n => n.CanClear))
            {
                var clear = Ui.Button(Words.T("Clear"), "AB.Button.Ghost", () => PhoneNotifHub.DismissAll(g), Words.T("Clear {0} notifications", g.App));
                clear.Margin = new Thickness(0); clear.Padding = new Thickness(8, 2, 8, 2);
                clear.ToolTip = Words.T("Clear these notifications on the phone too");
                DockPanel.SetDock(clear, Dock.Right);
                head.Children.Add(clear);
            }
            else if (!connected)
            {
                var off = Ui.Text(Words.T("Not connected"), "AB.Text.Caption");
                off.VerticalAlignment = VerticalAlignment.Center;
                DockPanel.SetDock(off, Dock.Right);
                head.Children.Add(off);
            }
            var title = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            title.Children.Add(AppIcon(g.Pkg, 22));
            var app = Ui.Text(g.App, "AB.Text", 13, FontWeights.SemiBold);
            app.TextWrapping = TextWrapping.NoWrap; app.TextTrimming = TextTrimming.CharacterEllipsis; app.VerticalAlignment = VerticalAlignment.Center;
            title.Children.Add(app);
            if (g.Items.Count > 1) title.Children.Add(Faint($"  {g.Items.Count}"));
            if (showPhone) title.Children.Add(Faint("  " + PhoneNotifHub.PhoneName(g.PhoneId)));
            head.Children.Add(title);
            stack.Children.Add(head);

            var shown = expanded ? g.Items : g.Items.Take(3).ToList();
            for (int i = 0; i < shown.Count; i++)
            {
                stack.Children.Add(Row(shown[i], connected));
                if (i < shown.Count - 1) stack.Children.Add(new Border { Height = 1, Background = new SolidColorBrush(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)), Margin = new Thickness(46, 0, 0, 0) });
            }
            if (g.Items.Count > 3)
            {
                var more = LinkText(expanded ? Words.T("Show less") : Words.T("Show {0} more", g.Items.Count - 3), () =>
                {
                    if (!_expandedGroups.Remove(g.Id)) _expandedGroups.Add(g.Id);
                    Rebuild();
                });
                more.Margin = new Thickness(46, 2, 0, 12);
                stack.Children.Add(more);
            }
            var card = Card(stack);
            card.Opacity = connected ? 1 : 0.6;
            return card;
        }

        private static TextBlock Faint(string s)
        {
            var t = Ui.Text(s, "AB.Text.Caption", 11.5);
            t.TextWrapping = TextWrapping.NoWrap; t.VerticalAlignment = VerticalAlignment.Center; t.Opacity = 0.75;
            return t;
        }

        private static TextBlock LinkText(string s, Action onClick)
        {
            var t = Ui.Text(s, "AB.Text.Caption", 11.5, FontWeights.Medium);
            t.Cursor = Cursors.Hand;
            t.HorizontalAlignment = HorizontalAlignment.Left;
            System.Windows.Automation.AutomationProperties.SetName(t, s);
            // Its own press too, so the row under it doesn't take this click as "open".
            t.MouseLeftButtonDown += (_, e) => e.Handled = true;
            t.MouseLeftButtonUp += (_, e) => { e.Handled = true; onClick(); };
            return t;
        }

        private static FrameworkElement AppIcon(string pkg, double size)
        {
            string path = PhoneNotifHub.IconPath(pkg);
            if (File.Exists(path))
            {
                try
                {
                    var bmp = new BitmapImage();
                    bmp.BeginInit();
                    bmp.CacheOption = BitmapCacheOption.OnLoad;
                    bmp.UriSource = new Uri(path);
                    bmp.DecodePixelWidth = (int)(size * 2);
                    bmp.EndInit();
                    var img = new Image { Source = bmp, Width = size, Height = size, FlowDirection = FlowDirection.LeftToRight };
                    img.Clip = new RectangleGeometry(new Rect(0, 0, size, size), size * 0.24, size * 0.24);
                    return new Border { Child = img, Margin = new Thickness(0, 0, 10, 0) };
                }
                catch { }
            }
            return new Border { Width = size, Height = size, CornerRadius = new CornerRadius(size * 0.24), Background = Ui.Res("AB.Secondary", Brushes.Gray), Margin = new Thickness(0, 0, 10, 0) };
        }

        /// <summary>More than the collapsed row shows: long text or more of the conversation.</summary>
        private static bool Expandable(PhoneNotif n) =>
            n.Msgs.Count > 4 || n.Body.Length > 150 || n.Body.Count(c => c == '\n') >= 3 || n.Msgs.Any(m => m.Text.Length > 90);

        private static Button RoundIcon(string glyph, string name, Action onClick)
        {
            var b = new Button
            {
                Content = glyph, FontFamily = (FontFamily)Application.Current.FindResource("AB.Icons"), FontSize = 8, Width = 20, Height = 20,
                Padding = new Thickness(0), Margin = new Thickness(6, 0, 0, 0), Style = Ui.Style("AB.Button.Ghost"), ToolTip = name,
            };
            System.Windows.Automation.AutomationProperties.SetName(b, name);
            b.Click += (_, e) => { e.Handled = true; onClick(); };
            return b;
        }

        private FrameworkElement Row(PhoneNotif n, bool connected)
        {
            bool expanded = _expandedRows.Contains(n.Id);
            var row = new StackPanel { Margin = new Thickness(46, 10, 14, 10) };
            var top = new DockPanel();
            var block = RoundIcon("", Words.T("Don't show this again"), () => PhoneNotifHub.Block(n));
            block.ToolTip = Words.T("Don't show this exact notification on this PC again (it still shows on the phone)");
            block.Visibility = Visibility.Hidden;
            var clear = RoundIcon("", Words.T("Clear"), () => PhoneNotifHub.Dismiss(n));
            clear.Visibility = Visibility.Hidden;
            DockPanel.SetDock(clear, Dock.Right); DockPanel.SetDock(block, Dock.Right);
            top.Children.Add(clear);
            top.Children.Add(block);
            var when = Faint(Ui.Ago(n.Ts));
            when.Margin = new Thickness(8, 0, 0, 0);
            DockPanel.SetDock(when, Dock.Right);
            top.Children.Add(when);
            var head = new TextBlock { TextTrimming = TextTrimming.CharacterEllipsis, Style = Ui.Style("AB.Text"), FontSize = 13 };
            head.Inlines.Add(new System.Windows.Documents.Run(n.Headline) { FontWeight = FontWeights.Medium });
            if (n.Conv != null && n.Conv != n.Title) head.Inlines.Add(new System.Windows.Documents.Run("  " + n.Conv) { FontSize = 11.5, Foreground = Ui.Res("AB.MutedForeground", Brushes.Gray) });
            top.Children.Add(head);
            row.Children.Add(top);

            if (n.Msgs.Count > 1)
            {
                foreach (var m in expanded ? n.Msgs : n.Msgs.Skip(Math.Max(0, n.Msgs.Count - 4)))
                {
                    var line = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = 12.5, Margin = new Thickness(0, 3, 0, 0), Style = Ui.Style("AB.Text.Caption") };
                    string who = m.From == null ? "You  " : m.From.Length > 0 ? m.From + "  " : "";
                    if (who.Length > 0) line.Inlines.Add(new System.Windows.Documents.Run(who) { Foreground = new SolidColorBrush(Color.FromRgb(0x7A, 0x7A, 0x80)) });
                    line.Inlines.Add(new System.Windows.Documents.Run(m.Text));
                    if (!expanded) { line.MaxHeight = 36; line.TextTrimming = TextTrimming.CharacterEllipsis; }
                    row.Children.Add(line);
                }
            }
            else if (n.Body.Length > 0)
            {
                var body = Ui.Text(n.Body, "AB.Text.Caption", 12.5);
                body.Margin = new Thickness(0, 4, 0, 0);
                if (!expanded) { body.MaxHeight = 70; body.TextTrimming = TextTrimming.CharacterEllipsis; }
                row.Children.Add(body);
            }
            if (Expandable(n))
            {
                var more = LinkText(expanded ? Words.T("Show less  ") : Words.T("Show more  "), () =>
                {
                    if (!_expandedRows.Remove(n.Id)) _expandedRows.Add(n.Id);
                    Rebuild();
                });
                more.Inlines.Clear();
                more.Inlines.Add(new System.Windows.Documents.Run(expanded ? (Words.T("Show less") + "  ") : (Words.T("Show more") + "  ")));
                more.Inlines.Add(new System.Windows.Documents.Run(expanded ? "" : "") { FontFamily = (FontFamily)Application.Current.FindResource("AB.Icons"), FontSize = 9 });
                System.Windows.Automation.AutomationProperties.SetName(more, expanded ? Words.T("Show less") : Words.T("Show the whole notification"));
                more.Margin = new Thickness(0, 6, 0, 0);
                row.Children.Add(more);
            }

            if (connected && _replyingId == n.Id)
            {
                var box = new TextBox { Style = Ui.Style("AB.TextBox"), AcceptsReturn = false, MinWidth = 180, Margin = new Thickness(0, 8, 6, 0) };
                System.Windows.Automation.AutomationProperties.SetName(box, Words.T("Message"));
                void Send() { PhoneNotifHub.Reply(n, box.Text); _replyingId = null; Rebuild(); }
                box.KeyDown += (_, e) =>
                {
                    if (e.Key == Key.Enter) { Send(); e.Handled = true; }
                    else if (e.Key == Key.Escape) { _replyingId = null; Rebuild(); e.Handled = true; }
                };
                var line = new DockPanel();
                var send = Ui.Button(Words.T("Send"), "AB.Button.Secondary", Send);
                send.Margin = new Thickness(0, 8, 0, 0);
                DockPanel.SetDock(send, Dock.Right);
                line.Children.Add(send);
                line.Children.Add(box);
                row.Children.Add(line);
                Dispatcher.BeginInvoke(new Action(() => box.Focus()), System.Windows.Threading.DispatcherPriority.Input);
            }
            else if (connected && (n.CanReply || n.Actions.Count > 0))
            {
                var buttons = new WrapPanel { Margin = new Thickness(0, 8, 0, 0) };
                if (n.CanReply) buttons.Children.Add(Ui.Button(n.ReplyLabel ?? Words.T("Reply"), "AB.Button.Secondary", () => { _replyingId = n.Id; Rebuild(); }));
                foreach (var a in n.Actions) buttons.Children.Add(Ui.Button(a.Label, "AB.Button.Secondary", () => PhoneNotifHub.Act(n, a)));
                row.Children.Add(buttons);
            }

            // The whole row: hover shows its buttons, a click opens it, a drag or two-finger swipe clears it.
            var hit = new Border { Background = Brushes.Transparent, Child = row, Tag = n.Id, RenderTransform = new TranslateTransform() };
            hit.MouseEnter += (_, _) => { block.Visibility = Visibility.Visible; if (connected && n.CanClear) clear.Visibility = Visibility.Visible; };
            hit.MouseLeave += (_, _) => { block.Visibility = Visibility.Hidden; clear.Visibility = Visibility.Hidden; };
            if (connected && PhoneNotifHub.CanOpen(n)) { hit.Cursor = Cursors.Hand; hit.ToolTip = Words.T("Open in the mirror window"); }
            hit.MouseLeftButtonDown += (_, e) =>
            {
                if (e.OriginalSource is DependencyObject d && IsInside<ButtonBase>(d, hit)) return;
                if (e.OriginalSource is DependencyObject d2 && IsInside<TextBox>(d2, hit)) return;
                _pressAt = e.GetPosition(this); _pressId = n.Id; _dragging = false;
            };
            var menu = new ContextMenu();
            void Item(string header, Action a) { var mi = new MenuItem { Header = header }; mi.Click += (_, _) => a(); menu.Items.Add(mi); }
            if (connected && PhoneNotifHub.CanOpen(n)) { Item(Words.T("Open in Mirror"), () => PhoneNotifHub.OpenInMirror(n)); Item(Words.T("Open on Phone"), () => PhoneNotifHub.OpenOnPhone(n)); }
            if (connected && n.CanClear) Item(Words.T("Clear"), () => PhoneNotifHub.Dismiss(n));
            Item(Words.T("Don't Show This Again"), () => PhoneNotifHub.Block(n));
            Item(Words.T("Copy Text"), () =>
            {
                try { Clipboard.SetText(string.Join("\n", new[] { n.Title, n.Body }.Where(x => x.Length > 0))); } catch { }
            });
            hit.ContextMenu = menu;
            _rows[n.Id] = hit;
            return hit;
        }

        private static bool IsInside<T>(DependencyObject d, DependencyObject stop) where T : DependencyObject
        {
            for (var cur = d; cur != null && cur != stop; cur = cur is Visual || cur is System.Windows.Media.Media3D.Visual3D ? VisualTreeHelper.GetParent(cur) : LogicalTreeHelper.GetParent(cur))
                if (cur is T) return true;
            return false;
        }

        private UIElement? BlockedSection()
        {
            var blocks = PhoneSettings.Blocks;
            if (blocks.Count == 0) return null;
            var stack = new StackPanel();
            var head = new DockPanel { Margin = new Thickness(14, 11, 14, 11), Background = Brushes.Transparent, Cursor = Cursors.Hand };
            var chevron = new TextBlock { Text = _blockedOpen ? "" : "", FontFamily = (FontFamily)Application.Current.FindResource("AB.Icons"), FontSize = 9, VerticalAlignment = VerticalAlignment.Center, Foreground = Ui.Res("AB.MutedForeground", Brushes.Gray) };
            DockPanel.SetDock(chevron, Dock.Right);
            head.Children.Add(chevron);
            var label = new TextBlock { Style = Ui.Style("AB.Text"), FontSize = 12.5, VerticalAlignment = VerticalAlignment.Center };
            label.Inlines.Add(new System.Windows.Documents.Run(Words.T("Blocked on this PC")) { FontWeight = FontWeights.Medium });
            label.Inlines.Add(new System.Windows.Documents.Run($"  {blocks.Count}") { FontSize = 11, Foreground = Ui.Res("AB.MutedForeground", Brushes.Gray) });
            head.Children.Add(label);
            head.MouseLeftButtonUp += (_, e) => { _blockedOpen = !_blockedOpen; e.Handled = true; Rebuild(); };
            stack.Children.Add(head);
            if (_blockedOpen)
            {
                var note = Ui.Text(Words.T("Only notifications with exactly this text are blocked. Other notifications from the same app still come through, and your phone still shows these."), "AB.Text.Caption", 11.5);
                note.Margin = new Thickness(14, 0, 14, 8);
                stack.Children.Add(note);
                foreach (var b in blocks)
                {
                    var line = new DockPanel { Margin = new Thickness(14, 10, 14, 10) };
                    var unblock = Ui.Button(Words.T("Unblock"), "AB.Button.Ghost", () => PhoneNotifHub.Unblock(b));
                    unblock.Margin = new Thickness(8, 0, 0, 0);
                    DockPanel.SetDock(unblock, Dock.Right);
                    line.Children.Add(unblock);
                    var icon = AppIcon(b.Pkg, 18);
                    icon.VerticalAlignment = VerticalAlignment.Top;
                    DockPanel.SetDock(icon, Dock.Left);
                    line.Children.Add(icon);
                    var words = new StackPanel();
                    var t = Ui.Text(b.Title.Length == 0 ? b.App : b.Title, "AB.Text", 12.5, FontWeights.Medium);
                    t.TextWrapping = TextWrapping.NoWrap; t.TextTrimming = TextTrimming.CharacterEllipsis;
                    words.Children.Add(t);
                    if (b.Text.Length > 0) { var x = Ui.Text(b.Text, "AB.Text.Caption", 12); x.MaxHeight = 34; x.TextTrimming = TextTrimming.CharacterEllipsis; words.Children.Add(x); }
                    words.Children.Add(Faint(b.App));
                    line.Children.Add(words);
                    stack.Children.Add(new Border { Height = 1, Background = new SolidColorBrush(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)) });
                    stack.Children.Add(line);
                }
            }
            return Card(stack);
        }

        // ---- swiping

        private void Move(string id, double dx)
        {
            if (!_rows.TryGetValue(id, out var row)) return;
            ((TranslateTransform)row.RenderTransform).X = dx;
            row.Opacity = 1 - Math.Min(Math.Abs(dx) / 320, 0.7);
        }

        private void Finish(SwipeTracker.Outcome o)
        {
            _swipeTimer.Stop();
            string? id = _lastSwipeId;
            if (id == null || !_rows.TryGetValue(id, out var row)) return;
            var tt = (TranslateTransform)row.RenderTransform;
            var n = PhoneNotifHub.Store.Items.TryGetValue(id, out var x) ? x : null;
            bool away = o == SwipeTracker.Outcome.Away && n != null && n.CanClear && PhoneNotifHub.IsConnected(n.PhoneId);
            double to = away ? Math.Sign(tt.X == 0 ? 1 : tt.X) * (ActualWidth + 40) : 0;
            var anim = new System.Windows.Media.Animation.DoubleAnimation(to, TimeSpan.FromMilliseconds(away ? 180 : 220))
            { EasingFunction = new System.Windows.Media.Animation.CubicEase { EasingMode = System.Windows.Media.Animation.EasingMode.EaseOut } };
            anim.Completed += (_, _) =>
            {
                if (away && n != null) PhoneNotifHub.Dismiss(n);
                else { tt.BeginAnimation(TranslateTransform.XProperty, null); tt.X = 0; row.Opacity = 1; }
            };
            tt.BeginAnimation(TranslateTransform.XProperty, anim);
            if (!away)
            {
                row.Opacity = 1;
                // A refused swipe on an ongoing one says why, as a click on Clear would.
                if (o == SwipeTracker.Outcome.Away && n != null && !n.CanClear) PhoneNotifHub.Dismiss(n);
            }
        }

        private string? _lastSwipeId;

        private IntPtr Hook(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
        {
            if (msg != WM_MOUSEHWHEEL) return IntPtr.Zero;
            int delta = (short)((wParam.ToInt64() >> 16) & 0xFFFF);
            var id = RowUnderMouse();
            if (id == null) return IntPtr.Zero;
            _lastSwipeId = id;
            Move(id, _swipe.Wheel(id, delta, DateTime.UtcNow));
            _swipeTimer.Start();
            handled = true;
            return IntPtr.Zero;
        }

        private string? RowUnderMouse()
        {
            var p = Mouse.GetPosition(this);
            for (var d = InputHitTest(p) as DependencyObject; d != null; d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d))
                if (d is Border b && b.Tag is string id && _rows.ContainsKey(id)) return id;
            return null;
        }

        private void OnMouseMove(object sender, MouseEventArgs e)
        {
            if (_pressAt is not Point start || _pressId == null || e.LeftButton != MouseButtonState.Pressed) return;
            var now = e.GetPosition(this);
            double dx = now.X - start.X, dy = now.Y - start.Y;
            if (!_dragging)
            {
                if (Math.Abs(dy) >= 8 && Math.Abs(dy) > Math.Abs(dx)) { _pressAt = null; return; } // scrolling, not swiping
                if (!SwipeTracker.IsSideways(dx, dy)) return;
                _dragging = true;
                Mouse.Capture(this);
            }
            _lastSwipeId = _pressId;
            Move(_pressId, _swipe.Drag(_pressId, dx, DateTime.UtcNow));
        }

        private void OnMouseUp(object sender, MouseButtonEventArgs e)
        {
            var id = _pressId;
            bool dragged = _dragging;
            _pressAt = null; _pressId = null; _dragging = false;
            if (dragged) { Mouse.Capture(null); Finish(_swipe.End()); e.Handled = true; return; }
            // A plain click opens it, like a tap in the phone's shade.
            if (id != null && PhoneNotifHub.Store.Items.TryGetValue(id, out var n) && _replyingId == null
                && PhoneNotifHub.IsConnected(n.PhoneId) && PhoneNotifHub.CanOpen(n))
                PhoneNotifHub.OpenInMirror(n);
        }
    }
}
