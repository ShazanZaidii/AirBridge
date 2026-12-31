using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using AirBridge.Net;

namespace AirBridge
{
    /// <summary>
    /// Screen Time: every device's time in one place (§15), like the Mac's page. Day or week, step back through the last
    /// 30 days, all devices together or one, the hours (or days) as bars, the most used apps, and each device's share.
    /// This PC's own numbers come from its tracker; the others' from their reports (fresh ones are asked for on open).
    /// </summary>
    public sealed class ScreenTimeWindow : Window
    {
        private static ScreenTimeWindow? _open;

        private readonly StackPanel _body = new();
        private readonly TextBlock _subtitle = Txt("", 13, Muted);
        private readonly TextBlock _dateLabel = Txt("", 12.5, null, FontWeights.SemiBold);
        private readonly Button _earlier, _later, _dayBtn, _weekBtn;
        private readonly DispatcherTimer _tick = new() { Interval = TimeSpan.FromSeconds(30) };
        private bool _week;
        private int _offset; // 0 = today / this week, -1 = the one before…
        private string? _device; // null = all devices
        private bool _pending;
        private StackPanel _left = new(), _right = new();

        private static Brush Res(string key, Brush fallback) => Application.Current?.TryFindResource(key) as Brush ?? fallback;
        private static Brush Muted => Res("AB.MutedForeground", Brushes.Gray);
        private static Brush Fg => Res("AB.Foreground", Brushes.White);
        private static readonly Brush Hairline = new SolidColorBrush(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF));
        private static readonly Brush BarBrush = new SolidColorBrush(Color.FromArgb(0xE6, 0xF2, 0xF2, 0xF3));
        private static readonly Brush BarDim = new SolidColorBrush(Color.FromArgb(0x33, 0xFF, 0xFF, 0xFF));

        public static void ShowWindow()
        {
            if (_open != null) { if (_open.WindowState == WindowState.Minimized) _open.WindowState = WindowState.Normal; _open.Activate(); return; }
            _open = new ScreenTimeWindow();
            _open.Show();
            _open.Activate();
        }

        private static TextBlock Txt(string s, double size, Brush? fg = null, FontWeight? w = null)
        {
            var t = new TextBlock { Text = s, FontSize = size, TextWrapping = TextWrapping.Wrap, Style = Application.Current?.TryFindResource("AB.Text") as Style };
            if (fg != null) t.Foreground = fg;
            if (w is FontWeight fw) t.FontWeight = fw;
            return t;
        }

        private ScreenTimeWindow()
        {
            Title = Words.T("Screen Time");
            MinWidth = 720; MinHeight = 420;
            UiKit.Dark(this);
            UiKit.Standard(this);

            _dayBtn = Seg(Words.T("Day"), () => { _week = false; _offset = 0; Rebuild(); });
            _weekBtn = Seg(Words.T("Week"), () => { _week = true; _offset = 0; Rebuild(); });
            _earlier = Step("", Words.T("Earlier"), () => { _offset--; Rebuild(); });
            _later = Step("", Words.T("Later"), () => { if (_offset < 0) { _offset++; Rebuild(); } });
            var today = new Button { Content = _dateLabel, Background = Brushes.Transparent, BorderThickness = new Thickness(0), MinWidth = 90, Cursor = Cursors.Hand, ToolTip = Words.T("Back to today"), Focusable = true, Template = SegTemplate, Padding = new Thickness(0, 4, 0, 5) };
            today.Click += (_, _) => { _offset = 0; Rebuild(); };

            var title = new StackPanel();
            title.Children.Add(Txt(Words.T("Screen Time"), 26, null, FontWeights.SemiBold));
            _subtitle.Margin = new Thickness(0, 3, 0, 0);
            title.Children.Add(_subtitle);
            var controls = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            controls.Children.Add(Pill(new StackPanel { Orientation = Orientation.Horizontal, Children = { _dayBtn, _weekBtn } }));
            controls.Children.Add(new Border { Width = 10 });
            controls.Children.Add(Pill(new StackPanel { Orientation = Orientation.Horizontal, Children = { _earlier, today, _later } }));
            var head = new DockPanel { Margin = new Thickness(24, 22, 24, 12) };
            DockPanel.SetDock(controls, Dock.Right);
            head.Children.Add(controls);
            head.Children.Add(title);

            _body.Margin = new Thickness(24, 0, 24, 24);
            var root = new DockPanel();
            DockPanel.SetDock(head, Dock.Top);
            root.Children.Add(head);
            root.Children.Add(new ScrollViewer { Content = _body, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Style = Application.Current?.TryFindResource("AB.ScrollViewer") as Style });
            Content = root;

            Action onChange = () => Schedule();
            ScreenTimeShown.Changed += onChange;
            _tick.Tick += (_, _) => { ScreenTimeShown.SetOwn(App.Peers?.OwnScreenTime()); Rebuild(); };
            _tick.Start();
            Closed += (_, _) => { ScreenTimeShown.Changed -= onChange; _tick.Stop(); _open = null; };
            ScreenTimeShown.SetOwn(App.Peers?.OwnScreenTime());
            ScreenTimeShown.RequestFresh();
            Rebuild();
        }

        private void Schedule()
        {
            if (_pending) return;
            _pending = true;
            Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => { _pending = false; Rebuild(); }));
        }

        private static Border Pill(UIElement child) => new()
        {
            Child = child, CornerRadius = new CornerRadius(16), Padding = new Thickness(3),
            Background = Res("AB.Fill", Brushes.DimGray), BorderBrush = Hairline, BorderThickness = new Thickness(1),
        };

        private static Button Seg(string label, Action onClick)
        {
            var b = new Button { Content = label, Padding = new Thickness(12, 4, 12, 5), BorderThickness = new Thickness(0), Cursor = Cursors.Hand, FontSize = 12.5 };
            System.Windows.Automation.AutomationProperties.SetName(b, label);
            b.Click += (_, _) => onClick();
            return b;
        }

        private static Button Step(string glyph, string label, Action onClick)
        {
            var b = new Button
            {
                Content = new TextBlock { Text = glyph, FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 10, Foreground = Muted },
                Width = 28, Height = 26, Background = Brushes.Transparent, BorderThickness = new Thickness(0), Cursor = Cursors.Hand, ToolTip = label,
            };
            b.Template = SegTemplate;
            System.Windows.Automation.AutomationProperties.SetName(b, label);
            b.Click += (_, _) => onClick();
            return b;
        }

        private static void StyleSeg(Button b, bool on)
        {
            b.Background = on ? Fg : Brushes.Transparent;
            b.Foreground = on ? Res("AB.Background", Brushes.Black) : Muted;
            b.FontWeight = on ? FontWeights.SemiBold : FontWeights.Normal;
            b.Template = SegTemplate;
        }

        private static readonly ControlTemplate SegTemplate = MakeSegTemplate();
        private static ControlTemplate MakeSegTemplate()
        {
            var t = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(13));
            bd.SetBinding(Border.BackgroundProperty, new System.Windows.Data.Binding("Background") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.PaddingProperty, new System.Windows.Data.Binding("Padding") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(ContentPresenter.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            cp.SetValue(ContentPresenter.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            t.VisualTree = bd;
            return t;
        }

        // ---- building

        private void Rebuild()
        {
            var board = ScreenTimeShown.Snapshot();
            if (_device != null && !board.Devices.ContainsKey(_device)) _device = null;
            StyleSeg(_dayBtn, !_week);
            StyleSeg(_weekBtn, _week);
            var now = DateTime.Now.Date;
            DateTime end = _week ? now.AddDays(7 * _offset) : now.AddDays(_offset);
            _later.IsEnabled = _offset < 0; _later.Opacity = _offset < 0 ? 1 : 0.35;
            bool earlier = (_week ? -_offset * 7 + 7 : -_offset + 1) < ScreenTimeBoard.KeepDays;
            _earlier.IsEnabled = earlier; _earlier.Opacity = earlier ? 1 : 0.35;
            _dateLabel.Text = _week
                ? (_offset == 0 ? Words.T("This week") : _offset == -1 ? Words.T("Last week") : end.AddDays(-6).ToString("d MMM"))
                : (_offset == 0 ? Words.T("Today") : _offset == -1 ? Words.T("Yesterday") : end.ToString("ddd d"));
            string range = _week ? $"{end.AddDays(-6):d MMM} – {end:d MMM}" : end.ToString("dddd d MMMM");
            _subtitle.Text = _device != null && board.Devices.TryGetValue(_device, out var dv) ? $"{range} · {dv.Name}" : range;

            _body.Children.Clear();
            if (board.Devices.Count == 0 || board.Devices.Values.All(d => d.Days.Count == 0)) { _body.Children.Add(Empty()); return; }
            if (board.Devices.Count > 1) _body.Children.Add(DevicePicker(board));

            IEnumerable<string>? ids = _device == null ? null : new[] { _device };
            _left = new StackPanel();
            _right = new StackPanel();
            if (_week) WeekView(board, end, ids); else DayView(board, end, ids);
            _left.Children.Add(DevicesCard(board, end));
            var columns = new Grid();
            columns.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.15, GridUnitType.Star) });
            columns.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(14) });
            columns.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            Grid.SetColumn(_right, 2);
            columns.Children.Add(_left);
            columns.Children.Add(_right);
            _body.Children.Add(columns);
            var foot = Txt(Words.T("Counted on your own devices. Nothing leaves them."), 11.5, Muted);
            foot.Margin = new Thickness(2, 6, 0, 0);
            _body.Children.Add(foot);
        }

        private static Border Card(UIElement child) => new()
        {
            Child = child, Background = Res("AB.Fill", Brushes.DimGray), BorderBrush = Hairline, BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(16), Padding = new Thickness(18, 16, 18, 16), Margin = new Thickness(0, 0, 0, 12),
        };

        private UIElement Empty()
        {
            var s = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(20, 60, 20, 60) };
            var h = Txt(Words.T("No screen time yet"), 18, null, FontWeights.SemiBold); h.TextAlignment = TextAlignment.Center;
            s.Children.Add(h);
            var t = Txt(Words.T("Your phone sends its screen time once AirBridge on it has Usage access. This PC counts its own while AirBridge runs."), 13, Muted);
            t.TextAlignment = TextAlignment.Center; t.MaxWidth = 420; t.Margin = new Thickness(0, 8, 0, 0);
            s.Children.Add(t);
            return Card(s);
        }

        private UIElement DevicePicker(ScreenTimeBoard board)
        {
            var row = new WrapPanel { Margin = new Thickness(0, 0, 0, 12) };
            row.Children.Add(Chip(Words.T("Every device together"), null));
            foreach (var (id, d) in board.Devices.OrderBy(kv => kv.Key == ScreenTimeShown.OwnId ? 0 : 1).ThenBy(kv => kv.Value.Name))
                row.Children.Add(Chip(d.Name.Length > 0 ? d.Name : Words.T("Device"), id));
            return row;
        }

        private UIElement Chip(string title, string? id)
        {
            bool on = _device == id;
            var chip = new Border
            {
                Child = Txt(title, 12, on ? Res("AB.Background", Brushes.Black) : Muted, on ? FontWeights.SemiBold : FontWeights.Normal),
                CornerRadius = new CornerRadius(14), Padding = new Thickness(12, 5, 12, 6), Margin = new Thickness(0, 0, 6, 6),
                Background = on ? Fg : Res("AB.Fill", Brushes.DimGray), BorderBrush = Hairline, BorderThickness = new Thickness(on ? 0 : 1), Cursor = Cursors.Hand,
            };
            System.Windows.Automation.AutomationProperties.SetName(chip, title);
            chip.MouseLeftButtonUp += (_, _) => { _device = id; Rebuild(); };
            return chip;
        }

        private void DayView(ScreenTimeBoard board, DateTime day, IEnumerable<string>? ids)
        {
            var d = board.Day(ScreenTimeAccumulator.DayKey(day), ids);
            var top = new StackPanel();
            top.Children.Add(Txt(ScreenTimeText.Duration(d.Seconds), 34, null, FontWeights.SemiBold));
            var extras = new List<string>();
            if (d.Unlocks is int u) extras.Add(Words.T("{0} pickups", u));
            if (d.Notifs is int n) extras.Add(Words.T("{0} notifications", n));
            if (extras.Count > 0) top.Children.Add(Txt(string.Join(" · ", extras), 12.5, Muted));
            var labels = Enumerable.Range(0, 24).Select(h => h % 6 == 0 ? (h == 0 ? Words.T("12 AM") : h == 6 ? Words.T("6 AM") : h == 12 ? Words.T("12 PM") : Words.T("6 PM")) : "").ToArray();
            if (d.HasHours) top.Children.Add(Bars(d.Hours.Select(x => (double)x).ToArray(), labels, 3600, i => (Words.Code == "en" ? $"{(i % 12 == 0 ? 12 : i % 12)} {(i < 12 ? "AM" : "PM")}" : $"{i}:00") + $": {ScreenTimeText.Duration(d.Hours[i])}"));
            _left.Children.Add(Card(top));
            _right.Children.Add(AppsCard(d.Apps));
        }

        private void WeekView(ScreenTimeBoard board, DateTime end, IEnumerable<string>? ids)
        {
            var week = board.Week(end, ids);
            long total = week.Sum(x => x.Seconds);
            int counted = week.Count(x => x.Seconds > 0);
            var top = new StackPanel();
            top.Children.Add(Txt(ScreenTimeText.Duration(total), 34, null, FontWeights.SemiBold));
            if (counted > 0) top.Children.Add(Txt(Words.T("Avg {0} a day", ScreenTimeText.Duration(total / counted)), 12.5, Muted));
            var labels = week.Select(x => DateTime.ParseExact(x.Day, "yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture).ToString("ddd")).ToArray();
            double max = Math.Max(3600, week.Max(x => x.Seconds));
            top.Children.Add(Bars(week.Select(x => (double)x.Seconds).ToArray(), labels, max, i => $"{labels[i]}: {ScreenTimeText.Duration(week[i].Seconds)}"));
            _left.Children.Add(Card(top));
            var apps = new Dictionary<string, ScreenTimeBoard.AppUse>();
            foreach (var (day, _) in week)
                foreach (var a in board.Day(day, ids).Apps)
                {
                    if (!apps.TryGetValue(a.Id, out var have)) apps[a.Id] = have = new ScreenTimeBoard.AppUse { Id = a.Id, Name = a.Name };
                    have.Seconds += a.Seconds;
                }
            _right.Children.Add(AppsCard(apps.Values.OrderByDescending(a => a.Seconds).ToList()));
        }

        /// <summary>Bars with a label row; <paramref name="scale"/> = the value of a full-height bar.</summary>
        private static UIElement Bars(double[] values, string[] labels, double scale, Func<int, string> tip)
        {
            const double H = 120;
            var grid = new Grid { Margin = new Thickness(0, 16, 0, 0) };
            grid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(H) });
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            double peak = values.Length == 0 ? 0 : values.Max();
            for (int i = 0; i < values.Length; i++)
            {
                grid.ColumnDefinitions.Add(new ColumnDefinition());
                double h = scale <= 0 ? 0 : Math.Min(1, values[i] / scale) * H;
                var bar = new Border
                {
                    Height = Math.Max(values[i] > 0 ? 2 : 1, h), VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(values.Length > 10 ? 1.5 : 6, 0, values.Length > 10 ? 1.5 : 6, 0),
                    CornerRadius = new CornerRadius(values.Length > 10 ? 2 : 5), Background = values[i] > 0 ? (values[i] >= peak ? BarBrush : BarDim) : Hairline, ToolTip = tip(i),
                };
                System.Windows.Automation.AutomationProperties.SetName(bar, tip(i));
                Grid.SetColumn(bar, i);
                grid.Children.Add(bar);
                if (labels[i].Length > 0)
                {
                    var l = Txt(labels[i], 11, Muted);
                    l.TextWrapping = TextWrapping.NoWrap;
                    l.Margin = new Thickness(values.Length > 10 ? 0 : 6, 6, 0, 0);
                    Grid.SetColumn(l, i); Grid.SetRow(l, 1);
                    if (values.Length > 10) Grid.SetColumnSpan(l, Math.Min(6, values.Length - i));
                    grid.Children.Add(l);
                }
            }
            return grid;
        }

        private static UIElement AppsCard(IReadOnlyList<ScreenTimeBoard.AppUse> apps)
        {
            var s = new StackPanel();
            s.Children.Add(Txt(Words.T("Most used"), 15, null, FontWeights.SemiBold));
            var shown = apps.Where(a => a.Seconds > 0).Take(12).ToList();
            if (shown.Count == 0) { var none = Txt(Words.T("Nothing used yet."), 13, Muted); none.Margin = new Thickness(0, 8, 0, 0); s.Children.Add(none); return Card(s); }
            double max = shown[0].Seconds;
            foreach (var a in shown)
            {
                var row = new DockPanel { Margin = new Thickness(0, 10, 0, 0) };
                var icon = AppIcon(a.Id);
                DockPanel.SetDock(icon, Dock.Left);
                row.Children.Add(icon);
                var time = Txt(ScreenTimeText.Duration(a.Seconds), 12.5, Muted);
                time.Margin = new Thickness(12, 0, 0, 0); time.VerticalAlignment = VerticalAlignment.Center; time.TextWrapping = TextWrapping.NoWrap;
                DockPanel.SetDock(time, Dock.Right);
                row.Children.Add(time);
                var mid = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
                var name = Txt(a.Name, 13, null, FontWeights.Medium); name.TextWrapping = TextWrapping.NoWrap; name.TextTrimming = TextTrimming.CharacterEllipsis;
                mid.Children.Add(name);
                var track = new Grid { Height = 4, Margin = new Thickness(0, 5, 0, 0) };
                track.Children.Add(new Border { Background = Hairline, CornerRadius = new CornerRadius(2) });
                track.Children.Add(new Border { Background = BarBrush, CornerRadius = new CornerRadius(2), HorizontalAlignment = HorizontalAlignment.Left });
                track.SizeChanged += (_, e) => ((Border)track.Children[1]).Width = Math.Max(3, e.NewSize.Width * a.Seconds / Math.Max(1, max));
                mid.Children.Add(track);
                row.Children.Add(mid);
                System.Windows.Automation.AutomationProperties.SetName(row, $"{a.Name}, {ScreenTimeText.Duration(a.Seconds)}");
                s.Children.Add(row);
            }
            return Card(s);
        }

        private static FrameworkElement AppIcon(string id)
        {
            string path = ScreenTimeShown.IconPath(id);
            if (File.Exists(path))
            {
                try
                {
                    var bmp = new BitmapImage();
                    bmp.BeginInit(); bmp.CacheOption = BitmapCacheOption.OnLoad; bmp.UriSource = new Uri(path); bmp.DecodePixelWidth = 56; bmp.EndInit();
                    var img = new Image { Source = bmp, Width = 28, Height = 28, FlowDirection = FlowDirection.LeftToRight, Clip = new RectangleGeometry(new Rect(0, 0, 28, 28), 7, 7) };
                    return new Border { Child = img, Margin = new Thickness(0, 0, 12, 0) };
                }
                catch { }
            }
            return new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(7), Background = Res("AB.Secondary", Brushes.Gray), Margin = new Thickness(0, 0, 12, 0) };
        }

        /// <summary>Each device's share of the day or week, and when it last reported.</summary>
        private UIElement DevicesCard(ScreenTimeBoard board, DateTime end)
        {
            var s = new StackPanel();
            s.Children.Add(Txt(Words.T("Devices"), 15, null, FontWeights.SemiBold));
            foreach (var (id, d) in board.Devices.OrderBy(kv => kv.Key == ScreenTimeShown.OwnId ? 0 : 1).ThenBy(kv => kv.Value.Name))
            {
                long secs = _week ? board.Week(end, new[] { id }).Sum(x => x.Seconds) : board.Day(ScreenTimeAccumulator.DayKey(end), new[] { id }).Seconds;
                var row = new DockPanel { Margin = new Thickness(0, 10, 0, 0) };
                var time = Txt(ScreenTimeText.Duration(secs), 12.5, Muted); time.TextWrapping = TextWrapping.NoWrap;
                DockPanel.SetDock(time, Dock.Right);
                row.Children.Add(time);
                var names = new StackPanel();
                names.Children.Add(Txt(d.Name.Length > 0 ? d.Name : Words.T("Device"), 13, null, FontWeights.Medium));
                if (id != ScreenTimeShown.OwnId) names.Children.Add(Txt(Words.T("Updated {0}", Ago(d.UpdatedUtc)), 11.5, Muted));
                row.Children.Add(names);
                s.Children.Add(row);
            }
            return Card(s);
        }

        private static string Ago(DateTime utc)
        {
            var dt = DateTime.UtcNow - utc;
            if (dt.TotalMinutes < 1) return Words.T("just now");
            if (dt.TotalHours < 1) return Words.T("{0} min ago", (int)dt.TotalMinutes);
            if (dt.TotalDays < 1) return Words.T("{0} h ago", (int)dt.TotalHours);
            return utc.ToLocalTime().ToString("d MMM");
        }
    }
}
