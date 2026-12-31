using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;
using AirBridge.Net;

namespace AirBridge
{
    /// <summary>
    /// First-run setup on Windows (issue #15), the same flow as the Mac's: a few skippable slides about what AirBridge does,
    /// then one full step per thing Windows needs (firewall, start with Windows, sharing this PC's notifications, the network
    /// check), each saying what it is for and what stops working without it, with a live state and a button that does it.
    /// Ends with pairing a phone. Opens by itself on the first launch and again from the tray's Settings.
    /// </summary>
    public sealed class SetupWindow : Window
    {
        private sealed record Step(string Glyph, string Title, string Why, string Without, string Action,
            Func<Task<StepState>> State, Func<Task> Run, string[]? How = null);
        private enum StepState { Done, Todo, Optional }

        private static (string Glyph, string Title, string Text)[] Slides => new (string Glyph, string Title, string Text)[]
        {
            ("", Words.T("Your computer and phone, one desk"), Words.T("Copy on one, paste on the other. Drop files across at full Wi-Fi speed. No cables, no accounts.")),
            ("", Words.T("One keyboard and mouse"), Words.T("Push the cursor off the edge of the screen and it carries on on your phone or another computer, typing included.")),
            ("", Words.T("Calls and notifications"), Words.T("Your phone's notifications and calls show up here, to answer, reply or clear.")),
            ("", Words.T("Screens in a window"), Words.T("See and control your phone or another computer in a window, use AirWeb for any browser, and see batteries and screen time in the desktop widgets.")),
        };

        private readonly List<Step> _steps;
        private readonly ContentControl _page = new();
        private readonly ContentControl _footer = new() { HorizontalContentAlignment = HorizontalAlignment.Stretch, Focusable = false };
        private readonly DispatcherTimer _refresh = new() { Interval = TimeSpan.FromSeconds(3) };
        private int _index;
        private int _asked;          // the newest ShowPage: an older one that is still waiting for an answer gives up
        private string _shown = "";  // what the page shows, so that it is only drawn again when that changed
        private bool _checking;
        private int _drawn = -1;

        private static Brush Res(string key) => (Brush)Application.Current.FindResource(key);

        public SetupWindow()
        {
            Title = Words.T("Set Up AirBridge");
            UiKit.Standard(this);
            ResizeMode = ResizeMode.NoResize;
            Foreground = Res("AB.Foreground");
            FontFamily = new FontFamily("Segoe UI Variable Text, Segoe UI");
            _steps = BuildSteps();

            var root = new Grid { Margin = new Thickness(64, 30, 64, 26) };
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            root.Children.Add(new ScrollViewer { Content = _page, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Focusable = false });
            _footer.Margin = new Thickness(0, 16, 0, 0);
            Grid.SetRow(_footer, 1);
            root.Children.Add(_footer);
            Content = root;

            UiKit.Dark(this); // before the window exists: later is too late for the dark title bar
            Loaded += (_, _) => _ = ShowPage();
            _refresh.Tick += async (_, _) =>
            {
                if (_index < Slides.Length || _checking) return;
                _checking = true;
                try { await ShowPage(onlyIfChanged: true); } catch (Exception ex) { Log.Warn($"setup: {ex.Message}"); } finally { _checking = false; }
            };
            _refresh.Start();
            Closed += (_, _) => _refresh.Stop();
        }

        /// <summary>Shown once, on the first launch of this install.</summary>
        public static void ShowIfFirstRun()
        {
            if (UiSettings.SetupShown) return;
            UiSettings.SetupShown = true;
            ShowNow();
        }

        public static void ShowNow()
        {
            var w = Application.Current.Windows.OfType<SetupWindow>().FirstOrDefault() ?? new SetupWindow();
            w.Show();
            w.Activate();
        }

        private List<Step> BuildSteps()
        {
            var steps = new List<Step>
            {
                new("", Words.T("Firewall"),
                    Words.T("Lets your phone and other computers find this PC and connect to it."),
                    Words.T("Other devices may not find this PC"),
                    Words.T("Allow AirBridge"),
                    async () => await FirewallHelper.IsConfiguredAsync(force: true) == true ? StepState.Done : StepState.Todo,
                    async () => { await FirewallHelper.AddRulesAsync(); }),
            };
            if (Startup.Supported)
                steps.Add(new("", Words.T("Start with Windows"),
                    Words.T("AirBridge starts with your computer, so devices reconnect by themselves."),
                    Words.T("Nothing connects until you open AirBridge."),
                    Words.T("Turn On"),
                    () => Task.FromResult(Startup.Enabled ? StepState.Done : StepState.Todo),
                    () => { Startup.Enabled = true; return Task.CompletedTask; }));
            steps.Add(new("\uEA8F", Words.T("Notifications and calls"),
                Words.T("Your phone's calls and notifications show up here, and so do your Mac's and Linux computer's. Answer, reply or clear them from this PC."),
                Words.T("You only see them on the device they arrived on."),
                Words.T("Show Them Here"),
                () => Task.FromResult(Phone.PhoneSettings.ShowNotifs && Phone.PhoneSettings.ShowCalls ? StepState.Done : StepState.Todo),
                () => { Phone.PhoneSettings.ShowNotifs = true; Phone.PhoneSettings.ShowCalls = true; return Task.CompletedTask; },
                new[]
                {
                    Words.T("On your phone: AirBridge, Settings, Notifications. Allow notification access when it asks."),
                    Words.T("On a Mac or Linux computer: AirBridge, Settings, and switch on sharing its notifications."),
                    Phone.PcNotifSource.Supported ? Words.T("This PC's own notifications can go to your other devices too: press the button below.")
                                                  : Words.T("This PC's own notifications can't go to your other devices yet. Windows allows that only for signed apps."),
                }));
            if (Phone.PcNotifSource.Supported)
                steps.Add(new("\uE8BD", Words.T("Share this PC's notifications"),
                    Words.T("Shows this PC's notifications on your Mac and other devices, where you can clear them."),
                    Words.T("Your other devices don't see this PC's notifications."), Words.T("Allow"),
                    async () => await Phone.PcNotifSource.AccessAllowed() ? StepState.Done : StepState.Todo,
                    async () => { await Phone.PcNotifSource.RequestAccess(); }));
            // AirBridge's widgets on the Widgets board: only the signed installer build can show them (WidgetFeed).
            if (Phone.WidgetFeed.Supported)
                steps.Add(new("\uF0E2", Words.T("Widgets"),
                    Words.T("AirBridge Batteries and AirBridge Screen Time on the Widgets board: your phone's battery and today's screen time at a glance. Open it with Win+W, then Add widgets."),
                    Words.T("Nothing breaks; you see batteries and screen time in AirBridge instead."),
                    "",
                    () => { Phone.WidgetFeed.Start(); return Task.FromResult(StepState.Done); },
                    () => Task.CompletedTask));
            steps.Add(new("\uE7F4", Words.T("Arrange your devices"),
                Words.T("Tell AirBridge where your phone and other computers sit. Push the pointer through that side of the screen and it lands on them."),
                Words.T("New devices are put on the right or the left by themselves."),
                Words.T("Open Displays"),
                () => Task.FromResult(StepState.Optional),
                () => { (Application.Current.Windows.OfType<DisplayArrangementWindow>().FirstOrDefault() ?? new DisplayArrangementWindow()).Show(); return Task.CompletedTask; },
                new[] { Words.T("To come back: push through the same side, or press Esc three times.") }));
            return steps;
        }

        // MARK: Pages

        /// <summary>Draws the current page. The answers it needs are collected first, so the page and its buttons change in one go.</summary>
        private async Task ShowPage(bool onlyIfChanged = false)
        {
            int ask = ++_asked, index = _index, total = Slides.Length + _steps.Count + 1;
            bool step = index >= Slides.Length && index < total - 1;
            var state = step ? await _steps[index - Slides.Length].State() : StepState.Optional;
            if (ask != _asked || index != _index) return; // another page was asked for meanwhile
            string now = step ? $"{index} {state}" : index < Slides.Length ? $"{index}"
                : $"{index} {App.Peers?.PairingUri} {string.Join(",", App.Peers?.Peers().Where(x => x.Platform == "android").Select(x => x.Name) ?? Array.Empty<string>())}";
            if (onlyIfChanged && now == _shown) return;
            _shown = now;
            _page.Content = index < Slides.Length ? SlidePage(index) : step ? StepPage(_steps[index - Slides.Length], index - Slides.Length + 1, state) : PairPage();
            _footer.Content = Footer(total, state);
            if (index != _drawn && _drawn >= 0 && SystemParameters.ClientAreaAnimation)
            {
                var ease = new System.Windows.Media.Animation.CubicEase { EasingMode = System.Windows.Media.Animation.EasingMode.EaseOut };
                var move = new TranslateTransform();
                _page.RenderTransform = move;
                move.BeginAnimation(TranslateTransform.XProperty, new System.Windows.Media.Animation.DoubleAnimation(index > _drawn ? 28 : -28, 0, TimeSpan.FromMilliseconds(240)) { EasingFunction = ease });
                _page.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(200)));
            }
            _drawn = index;
        }

        private static readonly FontFamily Glyphs = new("Segoe Fluent Icons, Segoe MDL2 Assets"), Display = new("Segoe UI Variable Display, Segoe UI");

        private UIElement Tile(string glyph, double size) => new Border
        {
            Width = size, Height = size, CornerRadius = new CornerRadius(size * 0.26), Background = Res("AB.Fill"), BorderBrush = Res("AB.Hairline"), BorderThickness = new Thickness(1),
            Child = new TextBlock { Text = glyph, FontFamily = Glyphs, FontSize = size * 0.42, Foreground = Res("AB.Foreground"), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
        };

        private UIElement SlidePage(int i)
        {
            var (glyph, title, text) = Slides[i];
            var p = new StackPanel { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
            p.Children.Add(Tile(glyph, 96));
            p.Children.Add(new TextBlock { Text = title, FontFamily = Display, FontSize = 30, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 26, 0, 0), HorizontalAlignment = HorizontalAlignment.Center });
            p.Children.Add(new TextBlock { Text = text, FontSize = 15, LineHeight = 23, Foreground = Res("AB.MutedForeground"), TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, MaxWidth = 460, Margin = new Thickness(0, 10, 0, 0) });
            return p;
        }

        private UIElement StepPage(Step s, int n, StepState state)
        {
            var p = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var head = new DockPanel { LastChildFill = true };
            var chip = Chip(state);
            DockPanel.SetDock(chip, Dock.Right);
            head.Children.Add(chip);
            var tile = Tile(s.Glyph, 56);
            DockPanel.SetDock(tile, Dock.Left);
            head.Children.Add(tile);
            var titles = new StackPanel { Margin = new Thickness(18, 0, 12, 0), VerticalAlignment = VerticalAlignment.Center };
            titles.Children.Add(new TextBlock { Text = Words.T("STEP {0} OF {1}", n, _steps.Count), FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = Res("AB.MutedForeground") });
            titles.Children.Add(new TextBlock { Text = s.Title, FontFamily = Display, FontSize = 26, FontWeight = FontWeights.SemiBold, TextTrimming = TextTrimming.CharacterEllipsis });
            head.Children.Add(titles);
            p.Children.Add(head);

            var body = new StackPanel();
            body.Children.Add(new TextBlock { Text = s.Why, FontSize = 15, LineHeight = 23, TextWrapping = TextWrapping.Wrap });
            if (s.How != null)
            {
                foreach (var line in s.How)
                {
                    var row = new DockPanel { Margin = new Thickness(0, 12, 0, 0) };
                    var dot = new System.Windows.Shapes.Ellipse { Width = 5, Height = 5, Fill = Res("AB.MutedForeground"), VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(2, 7, 12, 0) };
                    DockPanel.SetDock(dot, Dock.Left);
                    row.Children.Add(dot);
                    row.Children.Add(new TextBlock { Text = line, FontSize = 13.5, Foreground = Res("AB.MutedForeground"), TextWrapping = TextWrapping.Wrap });
                    body.Children.Add(row);
                }
            }
            else body.Children.Add(new TextBlock { Text = (Words.T("Without it:") + " ") + s.Without, FontSize = 13.5, Foreground = Res("AB.MutedForeground"), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 10, 0, 0) });
            p.Children.Add(new Border { Background = Res("AB.Fill"), BorderBrush = Res("AB.Hairline"), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(14), Padding = new Thickness(20, 18, 20, 20), Margin = new Thickness(0, 24, 0, 0), Child = body });

            if (state != StepState.Done && s.Action.Length > 0)
            {
                var b = PrimaryButton(s.Action);
                b.HorizontalAlignment = HorizontalAlignment.Left;
                b.Margin = new Thickness(0, 20, 0, 0);
                b.MinHeight = 38;
                b.Click += async (_, _) => { try { await s.Run(); } catch (Exception ex) { Log.Warn($"setup: {s.Title}: {ex.Message}"); } await ShowPage(); };
                p.Children.Add(b);
            }
            return p;
        }

        private UIElement PairPage()
        {
            var p = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var phones = App.Peers?.Peers().Where(x => x.Platform == "android").ToList() ?? new();
            p.Children.Add(new TextBlock { Text = "LAST STEP", FontSize = 10.5, FontWeight = FontWeights.SemiBold, Foreground = Res("AB.MutedForeground"), HorizontalAlignment = HorizontalAlignment.Center });
            p.Children.Add(new TextBlock { Text = phones.Count == 0 ? Words.T("Pair your phone") : (Words.T("Paired with") + " ") + string.Join(", ", phones.Select(x => x.Name)),
                FontFamily = Display, FontSize = 26, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 6, 0, 0), HorizontalAlignment = HorizontalAlignment.Center });
            if (phones.Count == 0)
            {
                if (App.Peers?.PairingUri is string uri)
                {
                    var qr = new Image { Source = UiKit.RenderQr(uri, 6), Width = 196, Height = 196, FlowDirection = FlowDirection.LeftToRight };
                    RenderOptions.SetBitmapScalingMode(qr, BitmapScalingMode.HighQuality);
                    p.Children.Add(new Border { Background = Brushes.White, CornerRadius = new CornerRadius(12), Padding = new Thickness(10), Margin = new Thickness(0, 16, 0, 0), HorizontalAlignment = HorizontalAlignment.Center, Child = qr });
                }
                p.Children.Add(new TextBlock { Text = Words.T("Open AirBridge on your phone, tap Add device and scan this code. Both screens then show the same 6 digits to confirm."),
                    FontSize = 13.5, Foreground = Res("AB.MutedForeground"), TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, MaxWidth = 440, Margin = new Thickness(0, 14, 0, 0) });
            }
            else
            {
                p.Children.Add(new TextBlock { Text = Words.T("You're all set. Everything here is also in AirBridge's tray menu and its Settings."),
                    FontSize = 14, Foreground = Res("AB.MutedForeground"), Margin = new Thickness(0, 14, 0, 0), HorizontalAlignment = HorizontalAlignment.Center });
            }
            return p;
        }

        private UIElement Footer(int total, StepState state)
        {
            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            if (_index > 0)
            {
                var back = QuietButton(Words.T("Back"));
                back.Click += async (_, _) => { _index--; await ShowPage(); };
                grid.Children.Add(back);
            }
            var right = new StackPanel { Orientation = Orientation.Horizontal };
            Grid.SetColumn(right, 2);
            if (_index < Slides.Length)
            {
                var skip = QuietButton(Words.T("Skip intro"));
                skip.Click += async (_, _) => { _index = Slides.Length; await ShowPage(); };
                var next = PrimaryButton(_index == Slides.Length - 1 ? Words.T("Set up AirBridge") : Words.T("Next"));
                next.Margin = new Thickness(8, 0, 0, 0);
                next.Click += async (_, _) => { _index++; await ShowPage(); };
                right.Children.Add(skip); right.Children.Add(next);
            }
            else if (_index < total - 1)
            {
                var next = state == StepState.Done ? PrimaryButton(Words.T("Next")) : QuietButton(Words.T("Skip"));
                next.Click += async (_, _) => { _index++; await ShowPage(); };
                right.Children.Add(next);
            }
            else
            {
                var tips = QuietButton(Words.T("Tips and shortcuts"));
                tips.Click += (_, _) => { Close(); GuideWindow.ShowNow(); };
                right.Children.Add(tips);
                var done = PrimaryButton(Words.T("Done"));
                done.Click += (_, _) => Close();
                right.Children.Add(done);
            }
            grid.Children.Add(right);

            // Where you are: one dot a page.
            var dots = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            for (int i = 0; i < total; i++)
                dots.Children.Add(new Border { Width = i == _index ? 18 : 6, Height = 6, CornerRadius = new CornerRadius(3), Margin = new Thickness(3, 0, 3, 0), Background = i == _index ? Res("AB.Foreground") : Res("AB.Border") });
            Grid.SetColumnSpan(dots, 3);
            grid.Children.Insert(0, dots);
            return grid;
        }

        private Border Chip(StepState s)
        {
            var (text, bg, fg) = s switch
            {
                StepState.Done => ("✓ Done", Brushes.White, Res("AB.Background")),
                StepState.Todo => (Words.T("Not yet"), Res("AB.Muted"), Res("AB.MutedForeground")),
                _ => ("Optional", Res("AB.Muted"), Res("AB.MutedForeground")),
            };
            return new Border { Background = bg, CornerRadius = new CornerRadius(12), Padding = new Thickness(10, 4, 10, 4), VerticalAlignment = VerticalAlignment.Center,
                Child = new TextBlock { Text = text, FontSize = 12, FontWeight = FontWeights.Medium, Foreground = fg } };
        }

        private Button PrimaryButton(string text) => new()
        {
            Content = text, Style = (Style)Application.Current.FindResource("AB.Button.Primary"), MinHeight = 34, Padding = new Thickness(18, 0, 18, 0),
        };

        private Button QuietButton(string text) => new()
        {
            Content = text, Style = (Style)Application.Current.FindResource("AB.Button.Secondary"), MinHeight = 34, Padding = new Thickness(14, 0, 14, 0),
        };
    }
}
