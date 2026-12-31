using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace AirBridge.Phone
{
    /// <summary>
    /// Small always-on-top call window (bottom right, never takes focus), with the same content as the Mac's: the
    /// caller's round photo or initials, name, "Mobile · phone name", round Decline / Accept while ringing, then the
    /// duration with Mute, Speaker (the phone's real state, §13.5) and End. Rings per <see cref="CallRinger"/>.
    /// </summary>
    public sealed class CallWindow : Window
    {
        private static readonly Dictionary<string, CallWindow> Open = new();
        private static readonly Dictionary<string, (string id, BitmapImage img)> Photos = new();
        /// <summary>Phones whose call was swiped away (or hidden from its menu): off screen, listed in the Notifications
        /// panel, back with a click there.</summary>
        private static readonly HashSet<string> InBackground = new();

        /// <summary>Raised (UI thread) when a call goes to or comes back from the background.</summary>
        public static event Action? BackgroundChanged;

        /// <summary>Calls in the background, for the Notifications panel.</summary>
        public static IReadOnlyList<PhoneCall> Backgrounded =>
            Open.Where(kv => InBackground.Contains(kv.Key) && !kv.Value._ended).Select(kv => kv.Value._call).ToList();

        /// <summary>Swiped away: nothing on screen and no ringing here; the call keeps going on the phone.</summary>
        public static void ToBackground(string phone)
        {
            if (!Open.TryGetValue(phone, out var w) || w._ended) return;
            InBackground.Add(phone);
            if (w._call.State == PhoneCallState.Ringing) CallRinger.Silence(phone);
            w.Hide();
            Net.Log.Info("call: sent to the background");
            BackgroundChanged?.Invoke();
        }

        /// <summary>From the Notifications panel: the call window comes back.</summary>
        public static void ShowCall(string phone)
        {
            if (!InBackground.Remove(phone) || !Open.TryGetValue(phone, out var w)) return;
            w._shift.X = 0; w.Opacity = 1;
            w.Show();
            BackgroundChanged?.Invoke();
        }

        private PhoneCall _call;
        private readonly Border _avatar = new() { Width = 44, Height = 44, CornerRadius = new CornerRadius(22), ClipToBounds = true };
        private readonly TextBlock _caller, _sub, _note;
        private readonly StackPanel _buttons = new() { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
        private readonly Button _close;
        private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromSeconds(1) };
        private bool _ended;

        private static readonly Brush Red = new SolidColorBrush(Color.FromRgb(0xFF, 0x3B, 0x30));
        private static readonly Brush Green = new SolidColorBrush(Color.FromRgb(0x34, 0xC7, 0x59));

        /// <summary>UI thread.</summary>
        public static void ShowOrUpdate(PhoneCall c, bool isNew)
        {
            if (Open.TryGetValue(c.PhoneId, out var w))
            {
                // A new call shows again even if the last one was in the background.
                if (c.Id != w._call.Id && InBackground.Remove(c.PhoneId)) { w.Show(); BackgroundChanged?.Invoke(); }
                w.Update(c);
                return;
            }
            w = new CallWindow(c);
            Open[c.PhoneId] = w;
            w.Closed += (_, _) => { if (Open.TryGetValue(c.PhoneId, out var cur) && cur == w) Open.Remove(c.PhoneId); };
            w.Show();
        }

        /// <summary>UI thread.</summary>
        public static void End(PhoneCall c)
        {
            if (Open.TryGetValue(c.PhoneId, out var w))
            {
                if (InBackground.Remove(c.PhoneId)) { BackgroundChanged?.Invoke(); w.Close(); }
                else w.ShowEnded();
            }
            if (Photos.TryGetValue(c.PhoneId, out var p) && p.id == c.Id) Photos.Remove(c.PhoneId);
        }

        /// <summary>UI thread.</summary>
        public static void Flash(string phone, string text)
        {
            if (Open.TryGetValue(phone, out var w)) { w._note.Text = text; w._note.Visibility = Visibility.Visible; }
            else App.Notify("AirBridge", text);
        }

        /// <summary>`call_photo` (may arrive just before its call). UI thread.</summary>
        public static void SetPhoto(string phone, string id, byte[] jpg)
        {
            try
            {
                var img = new BitmapImage();
                img.BeginInit();
                img.CacheOption = BitmapCacheOption.OnLoad;
                img.StreamSource = new MemoryStream(jpg);
                img.EndInit();
                img.Freeze();
                Photos[phone] = (id, img);
                if (Open.TryGetValue(phone, out var w) && w._call.Id == id) w.RenderAvatar();
            }
            catch (Exception ex) { Net.Log.Warn($"Caller photo: {ex.Message}"); }
        }

        private CallWindow(PhoneCall c)
        {
            _call = c;
            Title = Words.T("Call");
            WindowStyle = WindowStyle.None;
            AllowsTransparency = true;
            Background = Brushes.Transparent;
            ResizeMode = ResizeMode.NoResize;
            Topmost = true;
            ShowActivated = false;
            ShowInTaskbar = false;
            SizeToContent = SizeToContent.WidthAndHeight;

            _caller = Ui.Text("", "AB.Text", 15, FontWeights.SemiBold);
            _caller.TextTrimming = TextTrimming.CharacterEllipsis; _caller.TextWrapping = TextWrapping.NoWrap;
            _sub = Ui.Text("", "AB.Text.Caption");
            _sub.TextTrimming = TextTrimming.CharacterEllipsis; _sub.TextWrapping = TextWrapping.NoWrap;
            _note = Ui.Text("", "AB.Text.Caption");
            _note.Margin = new Thickness(0, 10, 0, 0);
            _note.Visibility = Visibility.Collapsed;

            _close = new Button
            {
                Content = new TextBlock { Text = "", FontFamily = new FontFamily("Segoe MDL2 Assets"), FontSize = 9 },
                Width = 20, Height = 20, Padding = new Thickness(0), Style = Ui.Style("AB.Button.Ghost"),
                HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top,
                Margin = new Thickness(4, 4, 0, 0), ToolTip = Words.T("Close"),
            };
            System.Windows.Automation.AutomationProperties.SetName(_close, Words.T("Close"));
            _close.Click += (_, _) =>
            {
                // Hides the window; the call keeps ringing on the phone.
                CallRinger.Dismiss(_call.PhoneId);
                Close();
            };

            var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 12, 0) };
            names.Children.Add(_caller);
            names.Children.Add(_sub);

            var row = new Grid();
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Grid.SetColumn(_avatar, 0); Grid.SetColumn(names, 1); Grid.SetColumn(_buttons, 2);
            row.Children.Add(_avatar); row.Children.Add(names); row.Children.Add(_buttons);

            var stack = new StackPanel();
            stack.Children.Add(row);
            stack.Children.Add(_note);

            var card = new Border
            {
                Width = 380, Padding = new Thickness(14, 12, 14, 12), CornerRadius = new CornerRadius(14),
                Background = Ui.Res("AB.Card", Brushes.DimGray), BorderBrush = Ui.Res("AB.Border", Brushes.Gray), BorderThickness = new Thickness(1),
                Child = stack,
            };
            var root = new Grid { Margin = new Thickness(12) };
            root.Effect = new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 24, Opacity = 0.35, ShadowDepth = 6, Direction = 270 };
            root.Children.Add(card);
            root.Children.Add(_close);
            Content = root;
            // Drag to move; drag sideways (or a two-finger swipe) to send it to the background; right-click or press and
            // hold for the call's options.
            card.RenderTransform = _shift;
            _card = card;
            card.MouseLeftButtonDown += (_, e) =>
            {
                if (e.ButtonState != MouseButtonState.Pressed) return;
                _pressAt = e.GetPosition(this);
                _swiping = false;
                _hold.Start();
                card.CaptureMouse();
            };
            card.MouseMove += (_, e) =>
            {
                if (_pressAt is not Point start || e.LeftButton != MouseButtonState.Pressed) return;
                var p = e.GetPosition(this);
                double dx = p.X - start.X, dy = p.Y - start.Y;
                if (!_swiping)
                {
                    if (Math.Abs(dx) < 4 && Math.Abs(dy) < 4) return;
                    _hold.Stop();
                    if (!SwipeTracker.IsSideways(dx, dy))
                    {
                        _pressAt = null;
                        card.ReleaseMouseCapture();
                        try { DragMove(); } catch { }
                        return;
                    }
                    _swiping = true;
                }
                Follow(dx);
            };
            card.MouseLeftButtonUp += (_, _) =>
            {
                _hold.Stop();
                bool swiped = _swiping;
                _pressAt = null; _swiping = false;
                card.ReleaseMouseCapture();
                if (swiped) Settle(Math.Abs(_shift.X) >= SwipeTracker.Threshold);
            };
            card.MouseRightButtonUp += (_, e) => { e.Handled = true; ShowMenu(); };
            _hold.Tick += (_, _) => { _hold.Stop(); if (_pressAt != null && !_swiping) { _pressAt = null; card.ReleaseMouseCapture(); ShowMenu(); } };
            _wheelTimer.Tick += (_, _) => { var o = _wheel.Tick(DateTime.UtcNow); if (o != SwipeTracker.Outcome.None) { _wheelTimer.Stop(); Settle(o == SwipeTracker.Outcome.Away); } };
            SourceInitialized += (_, _) => System.Windows.Interop.HwndSource.FromHwnd(new System.Windows.Interop.WindowInteropHelper(this).Handle)?.AddHook(WheelHook);

            _timer.Tick += (_, _) => RenderSub();
            Loaded += (_, _) =>
            {
                var wa = SystemParameters.WorkArea;
                Left = wa.Right - ActualWidth - 4;
                Top = wa.Bottom - ActualHeight - 4 - Open.Keys.ToList().IndexOf(_call.PhoneId) * (ActualHeight - 8);
                Opacity = 0;
                var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(220)) { EasingFunction = ease });
            };
            Closed += (_, _) => _timer.Stop();
            Update(c);
        }

        private readonly TranslateTransform _shift = new();
        private Border? _card;
        private Point? _pressAt;
        private bool _swiping;
        private readonly DispatcherTimer _hold = new() { Interval = TimeSpan.FromMilliseconds(550) };
        private readonly SwipeTracker _wheel = new();
        private readonly DispatcherTimer _wheelTimer = new() { Interval = TimeSpan.FromMilliseconds(40) };

        private IntPtr WheelHook(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
        {
            if (msg != 0x020E || _ended) return IntPtr.Zero; // WM_MOUSEHWHEEL
            int delta = (short)((wParam.ToInt64() >> 16) & 0xFFFF);
            Follow(_wheel.Wheel(_call.PhoneId, delta, DateTime.UtcNow));
            _wheelTimer.Start();
            handled = true;
            return IntPtr.Zero;
        }

        private void Follow(double dx)
        {
            _shift.BeginAnimation(TranslateTransform.XProperty, null);
            _shift.X = dx;
            if (_card != null) _card.Opacity = 1 - Math.Min(Math.Abs(dx) / 300, 0.7);
        }

        private void Settle(bool away)
        {
            if (away && !_ended)
            {
                var a = new DoubleAnimation(Math.Sign(_shift.X == 0 ? 1 : _shift.X) * 460, TimeSpan.FromMilliseconds(180)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
                a.Completed += (_, _) =>
                {
                    ToBackground(_call.PhoneId);
                    _shift.BeginAnimation(TranslateTransform.XProperty, null);
                    _shift.X = 0;
                    if (_card != null) _card.Opacity = 1;
                };
                _shift.BeginAnimation(TranslateTransform.XProperty, a);
                return;
            }
            _shift.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(240)) { EasingFunction = new BackEase { Amplitude = 0.3, EasingMode = EasingMode.EaseOut } });
            if (_card != null) _card.Opacity = 1;
        }

        /// <summary>The call's options: Answer / Decline while ringing, Mute; Hide; End Call.</summary>
        private void ShowMenu()
        {
            if (_ended) return;
            var c = _call;
            var m = new ContextMenu { PlacementTarget = this, Placement = System.Windows.Controls.Primitives.PlacementMode.MousePoint };
            void Item(string header, bool enabled, Action a) { var i = new MenuItem { Header = header, IsEnabled = enabled }; i.Click += (_, _) => a(); m.Items.Add(i); }
            if (c.State == PhoneCallState.Ringing)
            {
                Item("Answer", c.Can.Contains("answer"), () => PhoneNotifHub.AnswerHere(_call));
                Item("Decline", c.Can.Contains("decline"), () => PhoneNotifHub.CallAction(_call, "decline"));
            }
            else Item(c.Muted ? "Unmute" : "Mute", c.Can.Contains("mute"), () => PhoneNotifHub.CallAction(_call, _call.Muted ? "unmute" : "mute"));
            m.Items.Add(new Separator());
            Item(c.State == PhoneCallState.Ringing ? Words.T("Hide and Silence") : Words.T("Hide (Keep in Notifications)"), true, () => ToBackground(_call.PhoneId));
            if (c.State != PhoneCallState.Ringing)
            {
                m.Items.Add(new Separator());
                Item(Words.T("End Call"), c.Can.Contains("end"), () => PhoneNotifHub.CallAction(_call, "end"));
            }
            m.IsOpen = true;
        }

        private void Update(PhoneCall c)
        {
            bool newCall = c.Id != _call.Id;
            _call = c;
            _ended = false;
            _caller.Text = c.Caller;
            System.Windows.Automation.AutomationProperties.SetName(this, c.State == PhoneCallState.Ringing ? Words.T("Incoming call from {0}", c.Caller) : Words.T("Call with {0}", c.Caller));
            if (newCall) _note.Visibility = Visibility.Collapsed;
            RenderAvatar();
            RenderSub();
            if (c.State == PhoneCallState.Active && c.Since != null) _timer.Start(); else _timer.Stop();
            _close.Visibility = c.State == PhoneCallState.Ringing ? Visibility.Visible : Visibility.Collapsed;

            _buttons.Children.Clear();
            if (c.State == PhoneCallState.Ringing)
            {
                _buttons.Children.Add(Round("", "Decline", Red, c.Can.Contains("decline"), () => PhoneNotifHub.CallAction(_call, "decline")));
                _buttons.Children.Add(Round("", "Accept", Green, c.Can.Contains("answer"), () => PhoneNotifHub.AnswerHere(_call)));
            }
            else
            {
                _buttons.Children.Add(Toggle("", c.Muted ? "Unmute" : "Mute", c.Muted, c.Can.Contains("mute"), () => PhoneNotifHub.CallAction(_call, _call.Muted ? "unmute" : "mute")));
                var routes = RouteText.MenuRoutes(c.Routes);
                if (routes.Count > 0) _buttons.Children.Add(AudioButton(routes));
                else _buttons.Children.Add(Toggle("", "Speaker", c.Speaker, c.Can.Contains("speaker"), () => PhoneNotifHub.CallAction(_call, _call.Speaker ? "speaker_off" : "speaker_on")));
                _buttons.Children.Add(Round("", "End", Red, c.Can.Contains("end"), () => PhoneNotifHub.CallAction(_call, "end")));
            }
        }

        private void RenderAvatar()
        {
            if (Photos.TryGetValue(_call.PhoneId, out var p) && p.id == _call.Id)
            {
                _avatar.Background = new ImageBrush(p.img) { Stretch = Stretch.UniformToFill };
                _avatar.Child = null;
                return;
            }
            _avatar.Background = new LinearGradientBrush(Color.FromRgb(0xA8, 0xAD, 0xBA), Color.FromRgb(0x85, 0x8A, 0x96), 90);
            string? initials = CallerText.Initials(_call.Name);
            _avatar.Child = new TextBlock
            {
                Text = initials ?? "", // person glyph when there's no name
                FontFamily = initials == null ? new FontFamily("Segoe MDL2 Assets") : new FontFamily("Segoe UI"),
                FontSize = initials == null ? 20 : (initials.Length > 1 ? 16 : 18), FontWeight = FontWeights.SemiBold,
                Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
            };
        }

        private void RenderSub()
        {
            string phone = PhoneNotifHub.PhoneName(_call.PhoneId);
            if (_ended) { _sub.Text = Words.T("Call ended"); return; }
            string who = CallerText.Subtitle(string.IsNullOrEmpty(_call.Name) ? null : _call.Label, phone);
            _sub.Text = _call.State switch
            {
                PhoneCallState.Ringing => who,
                PhoneCallState.Held => Words.T("On hold · {0}", phone),
                _ when _call.Since is DateTimeOffset s => $"{CallerText.Duration(DateTimeOffset.Now - s)} · {phone}",
                _ => Words.T("On a call · {0}", phone),
            };
        }

        private void ShowEnded()
        {
            _ended = true;
            _timer.Stop();
            _buttons.Children.Clear();
            _close.Visibility = Visibility.Collapsed;
            _note.Visibility = Visibility.Collapsed;
            RenderSub();
            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1400) };
            t.Tick += (_, _) =>
            {
                t.Stop();
                if (!_ended) return; // a new call took over this window
                var fade = new DoubleAnimation(1, 0, TimeSpan.FromMilliseconds(200));
                fade.Completed += (_, _) => Close();
                BeginAnimation(OpacityProperty, fade);
            };
            t.Start();
        }

        /// <summary>A round coloured call button (red Decline / End, green Accept) with a phone glyph.</summary>
        private static Button Round(string glyph, string label, Brush fill, bool enabled, Action onClick)
        {
            var face = new Grid { Width = 36, Height = 36 };
            face.Children.Add(new Ellipse { Fill = fill });
            face.Children.Add(new TextBlock
            {
                Text = glyph, FontFamily = new FontFamily("Segoe MDL2 Assets"), FontSize = 15, Foreground = Brushes.White,
                HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
            });
            return Plain(face, label, enabled, onClick);
        }

        /// <summary>A grey round toggle; filled when on (the phone reports it on).</summary>
        private static Button Toggle(string glyph, string label, bool on, bool enabled, Action onClick)
        {
            var fg = Ui.Res("AB.Foreground", Brushes.White);
            var face = new Grid { Width = 36, Height = 36 };
            face.Children.Add(new Ellipse { Fill = on ? fg : Ui.Res("AB.Secondary", Brushes.Gray) });
            face.Children.Add(new TextBlock
            {
                Text = glyph, FontFamily = new FontFamily("Segoe MDL2 Assets"), FontSize = 14,
                Foreground = on ? Ui.Res("AB.Background", Brushes.Black) : fg,
                HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
            });
            var b = Plain(face, label, enabled, onClick);
            System.Windows.Automation.AutomationProperties.SetItemStatus(b, on ? Words.T("On") : Words.T("Off"));
            return b;
        }

        /// <summary>
        /// "Audio": a menu of the phone's routes (earpiece as the phone's name, speaker, wired and Bluetooth headsets by
        /// name) with a check on the one in use, like the Mac's, plus "This PC" (§13.4 hands-free) where it can carry calls.
        /// </summary>
        private Button AudioButton(IReadOnlyList<PhoneRoute> routes)
        {
            var current = routes.FirstOrDefault(r => r.Id == _call.Route);
            bool away = current != null && current.Kind != "earpiece"; // filled when the call isn't on the phone's earpiece
            string glyph = current != null ? RouteText.Glyph(current) : "\uE767";
            Button? b = null;
            b = Toggle(glyph, current != null ? Words.T("Audio") + ": " + RouteText.Name(current, PhoneNotifHub.PhoneName(_call.PhoneId)) : Words.T("Audio"), away, _call.Can.Contains("route"), () =>
            {
                var menu = new ContextMenu { PlacementTarget = b, Placement = System.Windows.Controls.Primitives.PlacementMode.Top };
                foreach (var r in routes)
                {
                    var item = new MenuItem
                    {
                        Header = RouteText.Name(r, PhoneNotifHub.PhoneName(_call.PhoneId)), IsCheckable = false, IsChecked = r.Id == _call.Route,
                        Icon = new TextBlock { Text = RouteText.Glyph(r), FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 13 },
                    };
                    var dev = r.Id;
                    item.Click += (_, _) => PhoneNotifHub.CallRoute(_call, dev);
                    menu.Items.Add(item);
                }
                if (CallAudio.Supported)
                {
                    var pc = _call.Routes.FirstOrDefault(r => r.Computer);
                    var here = new MenuItem
                    {
                        Header = Words.T("This PC"), IsChecked = pc != null && pc.Id == _call.Route,
                        Icon = new TextBlock { Text = "\uE7F8", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 13 },
                    };
                    here.Click += (_, _) => { if (pc != null) PhoneNotifHub.CallRoute(_call, pc.Id); else PhoneNotifHub.MoveHere(_call); };
                    menu.Items.Add(here);
                }
                menu.IsOpen = true;
            });
            return b;
        }

        private static Button Plain(UIElement face, string label, bool enabled, Action onClick)
        {
            var b = new Button
            {
                Content = face, Margin = new Thickness(8, 0, 0, 0), Padding = new Thickness(0), IsEnabled = enabled,
                Background = Brushes.Transparent, BorderThickness = new Thickness(0), Cursor = Cursors.Hand,
                ToolTip = label, Opacity = enabled ? 1 : 0.45, FocusVisualStyle = null,
                Template = PlainTemplate,
            };
            System.Windows.Automation.AutomationProperties.SetName(b, label);
            b.Click += (_, _) => onClick();
            return b;
        }

        /// <summary>No chrome: just the face, slightly dimmed while pressed.</summary>
        private static readonly ControlTemplate PlainTemplate = MakeTemplate();

        private static ControlTemplate MakeTemplate()
        {
            var t = new ControlTemplate(typeof(Button));
            var cp = new FrameworkElementFactory(typeof(ContentPresenter)) { Name = "cp" };
            t.VisualTree = cp;
            var pressed = new Trigger { Property = System.Windows.Controls.Primitives.ButtonBase.IsPressedProperty, Value = true };
            pressed.Setters.Add(new Setter(UIElement.OpacityProperty, 0.75, "cp"));
            t.Triggers.Add(pressed);
            return t;
        }
    }
}
