using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Shell;
using System.Windows.Threading;
using AirBridge.Input;

namespace AirBridge
{
    /// <summary>One mirror window per phone (§8.7, phone as source). Only reachable while a decoder exists
    /// (<see cref="PhoneMirrorHub.Available"/>).</summary>
    public static class PhoneMirrorWindows
    {
        private static readonly Dictionary<string, PhoneMirrorWindow> Open = new();

        public static bool IsOpen(string peerId) => Open.ContainsKey(peerId);

        /// <summary>UI thread.</summary>
        public static void Show(PeerInfo peer)
        {
            if (Open.TryGetValue(peer.Id, out var w)) { w.BringForward(); return; }
            w = new PhoneMirrorWindow(peer);
            Open[peer.Id] = w;
            w.Closed += (_, _) => Open.Remove(peer.Id);
            w.Show();
            w.Activate();
        }

        /// <summary>UI thread: a device offers its screen (8.7 mirror_offer). A window still open from before starts over.</summary>
        public static void Offered(PeerInfo peer)
        {
            if (Open.TryGetValue(peer.Id, out var w)) w.Close();
            Show(peer);
        }
    }

    /// <summary>
    /// Phone-shaped borderless window: a slim bar above the picture (close, minimise, phone name, Back / Home /
    /// Recents), the picture with the phone's corner radius, and the status overlays. Click = tap, drag = swipe,
    /// wheel = scroll, right-click or Esc = Back, Ctrl+1 Home, Ctrl+2 Recents, keys go to the phone.
    /// </summary>
    public sealed class PhoneMirrorWindow : Window
    {
        private const double BarHeight = 40, Gap = 6;
        private readonly PeerInfo _peer;
        private readonly PhoneMirrorSession _session;
        private readonly Border _phone = new();
        private readonly Grid _picture = new() { Background = Brushes.Black };
        private readonly Image _image = new() { Stretch = Stretch.Uniform };
        private readonly TextBlock _title = new(), _sub = new(), _hint = new();
        private readonly StackPanel _center = new() { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
        private readonly Border _hintPill = new();
        private readonly Button _retry = new() { Content = Words.T("Try Again") };
        private readonly Button _unlockButton = new() { Visibility = Visibility.Collapsed };
        private readonly TextBlock _unlockLabel = new();
        private readonly Border _bar = new();
        private readonly Ellipse _pointer = new() { Width = 22, Height = 22, IsHitTestVisible = false, Visibility = Visibility.Collapsed };
        private readonly Canvas _pointerLayer = new() { IsHitTestVisible = false };
        private WriteableBitmap? _bitmap;
        private PhoneMirrorState _state = new();
        private double _aspect = 9.0 / 19.5;
        private bool _buttonDown, _adjusting;
        private long _lastAbs;
        private readonly HashSet<int> _heldHids = new();
        private DispatcherTimer? _hintTimer;
        private DispatcherTimer? _unlockOfferTimer;
        private readonly Grid _root = new();
        private Button? _maxButton, _displayButton, _unlockBarButton;
        /// <summary>The frame before maximising, to go back to; null = not maximised.</summary>
        private Rect? _restore;
        /// <summary>Picture edge to edge: no room for the bar, which floats over the top while the pointer is near it.</summary>
        private bool _edge;
        private Size _sizeAtStart;
        [DllImport("user32.dll")] private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
        private const int WM_ENTERSIZEMOVE = 0x0231, WM_EXITSIZEMOVE = 0x0232;
        private double Chrome => _edge ? 0 : BarHeight + Gap;

        public PhoneMirrorWindow(PeerInfo peer)
        {
            _peer = peer;
            _session = new PhoneMirrorSession(peer.Id);
            if (PhoneMirrorHub.IsComputer(peer)) _aspect = 16.0 / 10.0; // until it says its real size
            Title = peer.Name;
            WindowStyle = WindowStyle.None;
            AllowsTransparency = true;
            Background = Brushes.Transparent;
            ResizeMode = ResizeMode.CanResize;
            WindowChrome.SetWindowChrome(this, new WindowChrome { CaptionHeight = 0, GlassFrameThickness = new Thickness(0), ResizeBorderThickness = new Thickness(6), UseAeroCaptionButtons = false });
            var wa = SystemParameters.WorkArea;
            var (iw, ih) = PhoneMirrorHub.IsComputer(peer)
                ? MirrorWindowGeometry.InitialComputer(_aspect, wa.Width, wa.Height, BarHeight + Gap)
                : MirrorWindowGeometry.InitialPhone(_aspect, wa.Width, wa.Height, BarHeight + Gap);
            Width = iw;
            Height = ih + BarHeight + Gap;
            MinWidth = 180;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            Content = Build();
            SizeChanged += (_, _) => KeepAspect();
            _picture.SizeChanged += (_, _) => { _sizeSettled.Stop(); _sizeSettled.Start(); };
            _sizeSettled.Tick += (_, _) => { _sizeSettled.Stop(); AskForSize(); };
            Loaded += (_, _) =>
            {
                AskForSize();
                _session.Start();
                Focus();
                if (!PhoneMirrorHub.IsComputer(peer) && Phone.PhoneUnlocker.StateOf(peer.Id)?.Locked == true)
                    OfferMirrorUnlock(appLockOnly: false);
            };
            Activated += (_, _) =>
            {
                if (!PhoneMirrorHub.IsComputer(peer) && Phone.PhoneUnlocker.StateOf(peer.Id)?.Locked == true)
                    OfferMirrorUnlock(appLockOnly: false);
            };
            Deactivated += (_, _) => ReleaseAll();
            Closed += (_, _) =>
            {
                _unlockOfferTimer?.Stop();
                Phone.PhoneUnlocker.Changed -= OnUnlockChanged;
                Phone.PhoneUnlocker.LockStateChanged -= OnUnlockStateChanged;
                CompositionTarget.Rendering -= OnRenderTick;
                UiSettings.MirrorQualityChanged -= OnQualityChanged;
                ReleaseAll();
                _session.Stop();
                PhoneMirrorHub.Unregister(_session);
            };
            UiSettings.MirrorQualityChanged += OnQualityChanged;
            Phone.PhoneUnlocker.Changed += OnUnlockChanged;
            Phone.PhoneUnlocker.LockStateChanged += OnUnlockStateChanged;
            _session.StateChanged += s => Dispatcher.BeginInvoke(() => Apply(s));
            // Paced: each picture waits for its moment on the display's refresh instead of showing the instant a Wi-Fi
            // burst delivers it (decoder thread → queue → WPF's render tick).
            _session.Frame += (w, hh, stride, px) =>
            {
                lock (_paced)
                {
                    _paced.Enqueue((_pacer.ShowAt(Clock()), w, hh, stride, px));
                    while (_paced.Count > 6) _paced.Dequeue();
                }
            };
            CompositionTarget.Rendering += OnRenderTick;
            PhoneMirrorHub.Register(_session);
            PreviewKeyDown += OnKeyDown;
            if (PhoneMirrorHub.IsComputer(_peer))
            {
                _chords = NewChords();
                UiSettings.KeyboardChanged += OnKeyboardSettings;
                Closed += (_, _) => { UiSettings.KeyboardChanged -= OnKeyboardSettings; StopCapture(); };
                Activated += (_, _) => { if (_full) Topmost = true; UpdateCapture(); };
                Deactivated += (_, _) => { if (_full) Topmost = false; UpdateCapture(); };
            }
            SourceInitialized += (_, _) => System.Windows.Interop.HwndSource.FromHwnd(new System.Windows.Interop.WindowInteropHelper(this).Handle)?.AddHook(SizeHook);
            // Maximised, the bar shows only while the pointer is near the top.
            PreviewMouseMove += (_, e) => { if (_edge) ShowFloatingBar(e.GetPosition(this).Y < 64); };
            MouseLeave += (_, _) => { if (_edge) ShowFloatingBar(false); };
            PreviewKeyUp += OnKeyUp;
            Opacity = 0;
            Loaded += (_, _) => BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(1, TimeSpan.FromMilliseconds(260))
            { EasingFunction = new System.Windows.Media.Animation.CubicEase { EasingMode = System.Windows.Media.Animation.EasingMode.EaseOut } });
        }

        public void BringForward()
        {
            if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
            Activate();
            if (_state.Phase == PhoneMirrorPhase.Stopped) Restart();
        }

        private UIElement Build()
        {
            var root = _root;
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(BarHeight) });
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(Gap) });
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

            // Bar: drag to move.
            _bar.Background = new SolidColorBrush(Color.FromArgb(0xE6, 0x2A, 0x2A, 0x2C));
            _bar.CornerRadius = new CornerRadius(15);
            _bar.Height = 30;
            _bar.MaxWidth = 360;
            _bar.BorderBrush = new SolidColorBrush(Color.FromArgb(0x1F, 0xFF, 0xFF, 0xFF));
            _bar.BorderThickness = new Thickness(0.5);
            _bar.MouseLeftButtonDown += (_, e) => { if (e.ButtonState == MouseButtonState.Pressed) DragMove(); };
            var bg = new Grid();
            bg.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            bg.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            bg.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var left = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(6, 0, 0, 0) };
            left.Children.Add(BarButton("", Words.T("Close"), Close));
            left.Children.Add(BarButton("", Words.T("Minimise"), () => WindowState = WindowState.Minimized));
            _maxButton = BarButton("\uE740", Words.T("Maximise"), ToggleMaximize);
            left.Children.Add(_maxButton);
            var name = new TextBlock { Text = _peer.Name, Foreground = new SolidColorBrush(Color.FromRgb(0xB0, 0xB0, 0xB5)), FontSize = 12, FontWeight = FontWeights.Medium,
                VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
            Grid.SetColumn(name, 1);
            var right = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 6, 0) };
            right.Children.Add(BarButton("\uE713", Words.T("Resolution") + ", " + Words.T("Frame rate"), ShowQualityMenu));
            if (PhoneMirrorHub.IsComputer(_peer))
            {
                _displayButton = BarButton("\uE7F4", Words.T("Displays"), ShowDisplayMenu);
                _displayButton.Visibility = Visibility.Collapsed; // until it says it has more than one
                right.Children.Add(_displayButton);
                right.Children.Add(BarButton("\uE765", Words.T("Keyboard"), ShowKeyboardMenu));
            }
            else if (_peer.Platform != "ios") // a computer has its own; these are an Android phone's
            {
                _unlockBarButton = BarButton("\uE785", Words.T("Unlock phone"), () => TriggerUnlock(_state.Phase == PhoneMirrorPhase.Stopped));
                _unlockBarButton.Visibility = Visibility.Collapsed;
                right.Children.Add(_unlockBarButton);
                right.Children.Add(BarButton("", Words.T("Back"), () => SendAction("back")));
                right.Children.Add(BarButton("", Words.T("Home"), () => SendAction("home")));
                right.Children.Add(BarButton("", Words.T("Recent apps"), () => SendAction("recents")));
            }
            Grid.SetColumn(right, 2);
            bg.Children.Add(left); bg.Children.Add(name); bg.Children.Add(right);
            _bar.Child = bg;
            root.Children.Add(_bar);

            // Phone picture.
            _phone.Background = new SolidColorBrush(Color.FromRgb(0x14, 0x14, 0x14));
            _phone.BorderBrush = new SolidColorBrush(Color.FromArgb(0x17, 0xFF, 0xFF, 0xFF));
            _phone.BorderThickness = new Thickness(1);
            _phone.SnapsToDevicePixels = true;
            RenderOptions.SetBitmapScalingMode(_image, BitmapScalingMode.HighQuality);
            _picture.Children.Add(_image);
            _title.Foreground = Brushes.White; _title.FontSize = 14; _title.FontWeight = FontWeights.SemiBold; _title.TextAlignment = TextAlignment.Center; _title.TextWrapping = TextWrapping.Wrap;
            _sub.Foreground = new SolidColorBrush(Color.FromArgb(0xB3, 0xFF, 0xFF, 0xFF)); _sub.FontSize = 12; _sub.TextAlignment = TextAlignment.Center; _sub.TextWrapping = TextWrapping.Wrap; _sub.Margin = new Thickness(0, 4, 0, 0);
            _unlockLabel.Text = Words.T("Unlock with Windows Hello");
            _unlockLabel.Foreground = new SolidColorBrush(Color.FromRgb(0x14, 0x14, 0x16));
            _unlockLabel.FontSize = 12.5;
            _unlockLabel.FontWeight = FontWeights.SemiBold;
            _unlockLabel.VerticalAlignment = VerticalAlignment.Center;
            var unlockContent = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            unlockContent.Children.Add(new TextBlock
            {
                Text = "\uE785",
                FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"),
                FontSize = 12,
                Foreground = new SolidColorBrush(Color.FromRgb(0x14, 0x14, 0x16)),
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 7, 0),
            });
            unlockContent.Children.Add(_unlockLabel);
            _unlockButton.Content = unlockContent;
            _unlockButton.Background = new SolidColorBrush(Color.FromArgb(0xEB, 0xF4, 0xF4, 0xF6));
            _unlockButton.BorderThickness = new Thickness(0);
            _unlockButton.Padding = new Thickness(16, 7, 16, 7);
            _unlockButton.Margin = new Thickness(0, 14, 0, 0);
            _unlockButton.HorizontalAlignment = HorizontalAlignment.Center;
            _unlockButton.Cursor = Cursors.Hand;
            _unlockButton.Focusable = false;
            _unlockButton.Template = BuildMonochromePillTemplate();
            _unlockButton.Click += (_, _) => TriggerUnlock(_state.Phase == PhoneMirrorPhase.Stopped);
            AutomationProperties_SetName(_unlockButton, Words.T("Unlock with Windows Hello"));
            _retry.Margin = new Thickness(0, 14, 0, 0);
            _retry.Padding = new Thickness(16, 6, 16, 6);
            _retry.HorizontalAlignment = HorizontalAlignment.Center;
            _retry.Click += (_, _) => Restart();
            _center.Margin = new Thickness(24);
            _center.Children.Add(_title); _center.Children.Add(_sub); _center.Children.Add(_unlockButton); _center.Children.Add(_retry);
            _picture.Children.Add(_center);
            _hint.Foreground = Brushes.White; _hint.FontSize = 11.5; _hint.TextWrapping = TextWrapping.Wrap; _hint.TextAlignment = TextAlignment.Center;
            _hintPill.Child = _hint;
            _hintPill.Background = new SolidColorBrush(Color.FromArgb(0x9E, 0, 0, 0));
            _hintPill.CornerRadius = new CornerRadius(14);
            _hintPill.Padding = new Thickness(12, 7, 12, 7);
            _hintPill.Margin = new Thickness(14, 0, 14, 18);
            _hintPill.VerticalAlignment = VerticalAlignment.Bottom;
            _hintPill.HorizontalAlignment = HorizontalAlignment.Center;
            _hintPill.IsHitTestVisible = false;
            _picture.Children.Add(_hintPill);
            _pointer.Fill = new SolidColorBrush(Color.FromArgb(0x6B, 0x8C, 0x8C, 0x8C));
            _pointer.Stroke = new SolidColorBrush(Color.FromArgb(0xD9, 0xFF, 0xFF, 0xFF));
            _pointer.StrokeThickness = 1.5;
            _pointerLayer.Children.Add(_pointer);
            _picture.Children.Add(_pointerLayer);
            _phone.Child = _picture;
            _phone.SizeChanged += (_, _) => UpdateCorner();
            Grid.SetRow(_phone, 2);
            root.Children.Add(_phone);

            _picture.MouseLeftButtonDown += OnDown;
            _picture.MouseMove += OnMove;
            _picture.MouseLeftButtonUp += OnUp;
            // A computer gets real right and middle clicks; a phone gets Back.
            _picture.MouseRightButtonDown += (_, e) =>
            {
                e.Handled = true;
                if (!PhoneMirrorHub.IsComputer(_peer)) { SendAction("back"); return; }
                if (!CanControl) { ViewOnlyHint(); return; }
                SendAbs(Point(e));
                Send(new JsonObject { ["t"] = "ptr_btn", ["b"] = 1, ["down"] = true });
            };
            _picture.MouseRightButtonUp += (_, e) =>
            {
                if (!PhoneMirrorHub.IsComputer(_peer) || !CanControl) return;
                e.Handled = true;
                Send(new JsonObject { ["t"] = "ptr_btn", ["b"] = 1, ["down"] = false });
            };
            _picture.MouseDown += (_, e) =>
            {
                if (e.ChangedButton != MouseButton.Middle || !PhoneMirrorHub.IsComputer(_peer) || !CanControl) return;
                e.Handled = true;
                SendAbs(Point(e));
                Send(new JsonObject { ["t"] = "ptr_btn", ["b"] = 2, ["down"] = true });
            };
            _picture.MouseUp += (_, e) =>
            {
                if (e.ChangedButton != MouseButton.Middle || !PhoneMirrorHub.IsComputer(_peer) || !CanControl) return;
                e.Handled = true;
                Send(new JsonObject { ["t"] = "ptr_btn", ["b"] = 2, ["down"] = false });
            };
            _picture.MouseWheel += OnWheel;
            _picture.MouseLeave += (_, _) => _pointer.Visibility = Visibility.Collapsed;
            Apply(_state);
            return root;
        }

        private Button BarButton(string glyph, string label, Action onClick)
        {
            var b = new Button
            {
                Content = new TextBlock { Text = glyph, FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 11, Foreground = new SolidColorBrush(Color.FromRgb(0xB0, 0xB0, 0xB5)) },
                Width = 26, Height = 26, Background = Brushes.Transparent, BorderThickness = new Thickness(0), ToolTip = label, Focusable = false,
            };
            AutomationProperties_SetName(b, label);
            b.Click += (_, _) => onClick();
            return b;
        }

        private static void AutomationProperties_SetName(DependencyObject d, string name) => System.Windows.Automation.AutomationProperties.SetName(d, name);

        private static ControlTemplate BuildMonochromePillTemplate()
        {
            var template = new ControlTemplate(typeof(Button));
            var border = new FrameworkElementFactory(typeof(Border));
            border.Name = "Bd";
            border.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Button.BackgroundProperty));
            border.SetValue(Border.CornerRadiusProperty, new CornerRadius(15));
            border.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Button.PaddingProperty));
            var content = new FrameworkElementFactory(typeof(ContentPresenter));
            content.SetValue(ContentPresenter.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            content.SetValue(ContentPresenter.VerticalAlignmentProperty, VerticalAlignment.Center);
            border.AppendChild(content);
            template.VisualTree = border;
            var hover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            hover.Setters.Add(new Setter(Border.BackgroundProperty, new SolidColorBrush(Color.FromRgb(0xFF, 0xFF, 0xFF)), "Bd"));
            var pressed = new Trigger { Property = System.Windows.Controls.Primitives.ButtonBase.IsPressedProperty, Value = true };
            pressed.Setters.Add(new Setter(Border.BackgroundProperty, new SolidColorBrush(Color.FromRgb(0xD8, 0xD8, 0xDC)), "Bd"));
            var disabled = new Trigger { Property = UIElement.IsEnabledProperty, Value = false };
            disabled.Setters.Add(new Setter(UIElement.OpacityProperty, 0.55, "Bd"));
            template.Triggers.Add(hover);
            template.Triggers.Add(pressed);
            template.Triggers.Add(disabled);
            return template;
        }

        private void Restart()
        {
            _bitmap = null;
            _image.Source = null;
            _session.Start();
        }

        // ---------------------------------------------------------------- state

        private void Apply(PhoneMirrorState s)
        {
            bool controlWas = CanControl;
            string? shapeWas = _state.CursorShape;
            // A computer's screen: its own name where the messages say "the phone".
            if (PhoneMirrorHub.IsComputer(_peer) && s.StopText is string st) s = s with { StopText = PhoneMirrorReducer.Wording(st, _peer.Name) };
            _state = s;
            if (CanControl != controlWas && PhoneMirrorHub.IsComputer(_peer)) UpdateCapture();
            if (CanControl && s.CursorShape is string shape && shape != shapeWas)
            {
                // The computer's cursor changed shape under a pointer that rests: show it now, not at the next move.
                _picture.Cursor = CursorFor(shape);
                _pointer.Visibility = Visibility.Collapsed;
            }
            if (s.DisplayW > 0 && s.DisplayH > 0)
            {
                double a = (double)s.DisplayW / s.DisplayH;
                if (Math.Abs(a - _aspect) > 0.002) Reshape(a);
            }
            if (_displayButton != null) _displayButton.Visibility = s.Displays.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
            UpdateCorner();
            bool overlay = true;
            _retry.Visibility = Visibility.Collapsed;
            _sub.Visibility = Visibility.Visible;
            switch (s.Phase)
            {
                case PhoneMirrorPhase.Connecting: _title.Text = Words.T("Connecting to {0}…", _peer.Name); _sub.Visibility = Visibility.Collapsed; break;
                case PhoneMirrorPhase.WaitingForConsent: _title.Text = Words.T("Allow on your phone"); _sub.Text = Words.T("Tap Allow on {0} to show its screen here.", _peer.Name); break;
                case PhoneMirrorPhase.Streaming:
                    if (s.Locked) { _title.Text = Words.T("Phone is locked"); _sub.Text = Words.T("Unlock {0} to continue.", _peer.Name); }
                    else if (!s.HasPicture) { _title.Text = Words.T("Starting…"); _sub.Visibility = Visibility.Collapsed; }
                    else overlay = false;
                    break;
                case PhoneMirrorPhase.Stopped:
                    _title.Text = s.StopText ?? Words.T("Stopped"); _sub.Visibility = Visibility.Collapsed; _retry.Visibility = Visibility.Visible;
                    break;
            }
            _center.Visibility = overlay ? Visibility.Visible : Visibility.Collapsed;
            _picture.Background = overlay && !s.Locked ? new SolidColorBrush(Color.FromRgb(0x1A, 0x1A, 0x1A)) : Brushes.Black;
            _image.Opacity = s.Locked ? 0.45 : 1;
            UpdateUnlockUi();
            UpdateHint();
            if (!CanControl) ReleaseAll();
        }

        private void OnUnlockChanged() => Dispatcher.BeginInvoke(new Action(UpdateUnlockUi));

        private void OnUnlockStateChanged(string peerId, Phone.PhoneLockState? oldState, Phone.PhoneLockState newState)
        {
            if (peerId != _peer.Id || PhoneMirrorHub.IsComputer(_peer)) return;
            Dispatcher.BeginInvoke(new Action(() =>
            {
                UpdateUnlockUi();
                if (newState.Openable && (oldState?.Openable != true || oldState.What != newState.What))
                    OfferMirrorUnlock(appLockOnly: true);
            }));
        }

        private void UpdateUnlockUi()
        {
            if (PhoneMirrorHub.IsComputer(_peer) || _peer.Platform == "ios") return;
            bool canUnlock = Phone.PhoneUnlocker.CanUnlock(_peer.Id);
            bool busy = Phone.PhoneUnlocker.IsBusy(_peer.Id);
            if (_unlockBarButton != null)
            {
                _unlockBarButton.Visibility = canUnlock ? Visibility.Visible : Visibility.Collapsed;
                _unlockBarButton.IsEnabled = !busy;
            }
            bool stoppedLocked = _state.Phase == PhoneMirrorPhase.Stopped && _state.StopText == Words.T("Phone is locked");
            bool showOverlay = (_state.Phase == PhoneMirrorPhase.Streaming && _state.Locked && canUnlock)
                || (stoppedLocked && (canUnlock || (Phone.PhoneUnlocker.IsAvailable && Phone.PhoneUnlocker.HasState(_peer.Id))));
            _unlockButton.Visibility = showOverlay ? Visibility.Visible : Visibility.Collapsed;
            _unlockButton.IsEnabled = !busy;
            _unlockLabel.Text = busy ? Words.T("Unlocking…") : Words.T("Unlock with Windows Hello");
        }

        private void OfferMirrorUnlock(bool appLockOnly)
        {
            if (PhoneMirrorHub.IsComputer(_peer) || _peer.Platform == "ios") return;
            _unlockOfferTimer?.Stop();
            _unlockOfferTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(appLockOnly ? 600 : 200) };
            _unlockOfferTimer.Tick += (_, _) =>
            {
                _unlockOfferTimer?.Stop();
                if (!IsLoaded || !IsActive) return;
                var st = Phone.PhoneUnlocker.StateOf(_peer.Id);
                if (st is not { Locked: true }) return;
                if (appLockOnly && (!st.Openable || _state.Phase != PhoneMirrorPhase.Streaming || !_state.HasPicture || _state.Locked)) return;
                bool thenRetry = _state.Phase == PhoneMirrorPhase.Stopped;
                Phone.PhoneUnlocker.TryOfferOnCross(_peer.Id, _peer.Name, o => OnUnlockAttemptDone(o, thenRetry));
            };
            _unlockOfferTimer.Start();
        }

        private void TriggerUnlock(bool thenRetry) =>
            Phone.PhoneUnlocker.UnlockNow(_peer.Id, _peer.Name, o => OnUnlockAttemptDone(o, thenRetry));

        private void OnUnlockAttemptDone(Phone.UnlockOutcome outcome, bool thenRetry) =>
            Dispatcher.BeginInvoke(new Action(() =>
            {
                UpdateUnlockUi();
                if (outcome.Kind == Phone.UnlockOutcomeKind.Opened)
                {
                    if (thenRetry && _state.Phase == PhoneMirrorPhase.Stopped) Restart();
                }
                else if (Phone.UnlockOutcome.Text(outcome, _peer.Name) is string msg)
                {
                    Flash(msg);
                }
            }));

        private void UpdateHint(string? transient = null)
        {
            string? text = transient;
            if (text == null && _state.Phase == PhoneMirrorPhase.Streaming && _state.HasPicture && !_state.Control && !_state.Locked && _peer.Platform != "ios")
                text = Words.T("Turn on AirBridge Universal Control on the phone to control it");
            _hint.Text = text ?? "";
            _hintPill.Visibility = text == null ? Visibility.Collapsed : Visibility.Visible;
        }

        private void Flash(string text)
        {
            UpdateHint(text);
            _hintTimer?.Stop();
            _hintTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(4) };
            _hintTimer.Tick += (_, _) => { _hintTimer?.Stop(); UpdateHint(); };
            _hintTimer.Start();
        }

        private void UpdateCorner()
        {
            double w = _phone.ActualWidth, h = _phone.ActualHeight;
            if (w <= 0 || h <= 0) return;
            double shortSide = Math.Min(w, h), dispShort = Math.Min(_state.DisplayW, _state.DisplayH);
            // A computer's screen is square: only a slight window rounding, so nothing of it is cut off.
            double r = _full ? 0 : PhoneMirrorHub.IsComputer(_peer) ? 6
                : _state.Corner > 0 && dispShort > 0 ? _state.Corner * shortSide / dispShort : shortSide * 0.1;
            r = Math.Min(r, shortSide / 4);
            _phone.CornerRadius = new CornerRadius(r);
            _picture.Clip = new RectangleGeometry(new Rect(0, 0, Math.Max(0, w - 2), Math.Max(0, h - 2)), Math.Max(0, r - 1), Math.Max(0, r - 1));
        }

        private void Reshape(double a)
        {
            if (_full) { _aspect = a; FitPictureFull(); return; }
            if (_restore != null) { _aspect = a; FitMaximized(); return; } // turned while maximised: fill the screen again
            double phoneW = Width, phoneH = Height - BarHeight - Gap;
            bool rotated = (a > 1) != (_aspect > 1);
            _aspect = a;
            double w, h;
            if (rotated) { w = phoneH; h = w / a; } else { h = phoneH; w = h * a; }
            var area = SystemParameters.WorkArea;
            if (h > area.Height - BarHeight - Gap - 20) { h = area.Height - BarHeight - Gap - 20; w = h * a; }
            if (w > area.Width - 40) { w = area.Width - 40; h = w / a; }
            double cx = Left + Width / 2, cy = Top + Height / 2;
            _adjusting = true;
            Width = Math.Round(w);
            Height = Math.Round(h + BarHeight + Gap);
            Left = Math.Max(area.Left, cx - Width / 2);
            Top = Math.Max(area.Top, cy - Height / 2);
            _adjusting = false;
        }

        private void KeepAspect()
        {
            if (_adjusting || _full) return;
            double want = Math.Round(Width / _aspect + Chrome);
            if (Math.Abs(want - Height) < 1) return;
            _adjusting = true;
            Height = want;
            _adjusting = false;
        }

        // ---------------------------------------------------------------- maximise

        /// <summary>Maximise: the picture alone fills the screen at its own shape, edge to edge; again = back to before.</summary>
        public void ToggleMaximize()
        {
            if (PhoneMirrorHub.IsComputer(_peer)) { ToggleFull(); return; }
            if (_restore is Rect r)
            {
                _restore = null;
                SetEdge(false);
                Place(r);
            }
            else
            {
                _restore = new Rect(Left, Top, Width, Height);
                SetEdge(true);
                FitMaximized();
            }
            UpdateMaxButton();
        }

        // ---------------------------------------------------------------- full screen (a computer's screen)

        private bool _full;

        /// <summary>A computer's screen goes truly full screen: the whole monitor, over the taskbar, the picture fitted on black.</summary>
        private void ToggleFull()
        {
            if (_full)
            {
                _full = false;
                Topmost = false;
                Background = Brushes.Transparent;
                _phone.Width = double.NaN; _phone.Height = double.NaN;
                _phone.HorizontalAlignment = HorizontalAlignment.Stretch; _phone.VerticalAlignment = VerticalAlignment.Stretch;
                SetEdge(false);
                if (_restore is Rect r) { _restore = null; Place(r); }
            }
            else
            {
                _restore = new Rect(Left, Top, Width, Height);
                _full = true;
                SetEdge(true);
                Background = Brushes.Black;
                Topmost = true;
                Place(MonitorHere());
                FitPictureFull();
                _keysSuspended = false;
                if (!UiSettings.KeyGuideShown(_peer.Platform)) ShowKeyboardGuide();
            }
            UpdateCorner();
            UpdateMaxButton();
            UpdateCapture();
        }

        /// <summary>The picture at its own shape, as large as the screen allows, centred: a click lands where it shows.</summary>
        private void FitPictureFull()
        {
            double w = Width, h = Height, pw = w, ph = w / _aspect;
            if (ph > h) { ph = h; pw = h * _aspect; }
            _phone.Width = Math.Round(pw); _phone.Height = Math.Round(ph);
            _phone.HorizontalAlignment = HorizontalAlignment.Center; _phone.VerticalAlignment = VerticalAlignment.Center;
        }

        private Rect MonitorHere()
        {
            try
            {
                var hwnd = new System.Windows.Interop.WindowInteropHelper(this).Handle;
                var mi = new NativeMethods.MONITORINFOEX { cbSize = Marshal.SizeOf<NativeMethods.MONITORINFOEX>() };
                if (hwnd != IntPtr.Zero && NativeMethods.GetMonitorInfo(MonitorFromWindow(hwnd, 2 /* nearest */), ref mi))
                {
                    var m = PresentationSource.FromVisual(this)?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;
                    return new Rect(m.Transform(new Point(mi.rcMonitor.left, mi.rcMonitor.top)), m.Transform(new Point(mi.rcMonitor.right, mi.rcMonitor.bottom)));
                }
            }
            catch { }
            return new Rect(0, 0, SystemParameters.PrimaryScreenWidth, SystemParameters.PrimaryScreenHeight);
        }

        // ---------------------------------------------------------------- keyboard (a computer's screen)

        private KeyChords? _chords;
        private KeyboardCapture? _capture;
        /// <summary>Ctrl+Alt gave the keyboard back: not captured again until the picture is clicked or full screen is entered again.</summary>
        private bool _keysSuspended;
        private readonly HashSet<int> _compHeld = new();
        private readonly List<long> _escapes = new();

        private KeyChords? NewChords() =>
            KeyChords.For("windows", _peer.Platform, UiSettings.ShortcutsLikeThisPc ? KeyStyle.Home : KeyStyle.Printed);

        private void OnKeyboardSettings() => Dispatcher.BeginInvoke(() =>
        {
            ReleaseComputerKeys();
            _chords = NewChords();
            UpdateCapture();
        });

        /// <summary>Capture while: full screen, this window in front, it takes input, switched on, not given back.</summary>
        private void UpdateCapture()
        {
            bool want = PhoneMirrorHub.IsComputer(_peer) && _full && IsActive && UiSettings.CaptureKeyboard && !_keysSuspended && CanControl
                && !OwnedWindows.OfType<KeyboardGuideWindow>().Any();
            if (want && _capture == null)
            {
                var c = new KeyboardCapture(() => IsActive, (vk, scan, ext, down) => ComputerKey(KeyMap.ToHid(vk, scan, ext), down, false), () =>
                    Dispatcher.BeginInvoke(() =>
                    {
                        StopCapture();
                        _keysSuspended = true;
                        Flash(Words.T("Keyboard given back to this PC. Click the screen to capture it again."));
                    }));
                if (c.Ok) { _capture = c; Flash(Words.T("Every key goes to {0}. Esc three times leaves full screen.", _peer.Name)); }
                else { c.Dispose(); Flash(Words.T("Couldn't capture the keyboard; shortcuts stay on this PC.")); }
            }
            else if (!want && _capture != null) StopCapture();
        }

        private void StopCapture()
        {
            _capture?.Dispose();
            _capture = null;
            ReleaseComputerKeys();
        }

        /// <summary>One key going up or down for a computer, through the mapping.</summary>
        private void ComputerKey(int hid, bool down, bool repeat)
        {
            // Esc three times: out of full screen, keyboard and mouse back here, as everywhere in AirBridge. Works whatever the other
            // computer does; the first two reach it, it may need them.
            if (hid == 0x29 && down && !repeat && _full)
            {
                long at = Environment.TickCount64;
                _escapes.RemoveAll(x => at - x > 900);
                _escapes.Add(at);
                if (_escapes.Count >= 3)
                {
                    _escapes.Clear();
                    Dispatcher.BeginInvoke(() => { if (_full) ToggleFull(); Flash(Words.T("Out of full screen. Your keyboard and mouse are this PC's again.")); });
                    return;
                }
            }
            if (hid == 0 || !CanControl) return;
            if (down) _compHeld.Add(hid); else if (!_compHeld.Remove(hid)) return;
            if (_chords == null)
            {
                var m = new JsonObject { ["t"] = "key", ["hid"] = hid, ["down"] = down, ["mods"] = Mods() };
                if (repeat) m["rep"] = true;
                Send(m);
                return;
            }
            foreach (var k in _chords.Key(hid, down))
            {
                var m = new JsonObject { ["t"] = "key", ["hid"] = k.Hid, ["down"] = k.Down, ["mods"] = _chords.Mods };
                if (repeat && k.Hid == hid) m["rep"] = true;
                Send(m);
            }
        }

        private void ReleaseComputerKeys()
        {
            if (_chords != null) foreach (var k in _chords.ReleaseAll()) Send(new JsonObject { ["t"] = "key", ["hid"] = k.Hid, ["down"] = false, ["mods"] = 0 });
            else foreach (int hid in _compHeld) Send(new JsonObject { ["t"] = "key", ["hid"] = hid, ["down"] = false, ["mods"] = 0 });
            _compHeld.Clear();
        }

        private void ShowKeyboardGuide()
        {
            var g = new KeyboardGuideWindow(_peer.Name, _peer.Platform) { Owner = this };
            g.Closed += (_, _) => { Activate(); UpdateCapture(); };
            g.Show();
        }

        /// <summary>How sharp and how smooth (MirrorQuality): the same choice for every shown screen.</summary>
        private void ShowQualityMenu()
        {
            var menu = new ContextMenu { PlacementTarget = this };
            var res = new MenuItem { Header = Words.T("Resolution") };
            foreach (var r in MirrorQuality.Resolutions)
            {
                var item = new MenuItem { Header = r == "auto" ? Words.T("Auto") : r, IsCheckable = true, IsChecked = UiSettings.MirrorResolution == r };
                item.Click += (_, _) => UiSettings.MirrorResolution = r;
                res.Items.Add(item);
            }
            var fps = new MenuItem { Header = Words.T("Frame rate") };
            int own = MirrorQuality.Fps(0, HzHere());
            foreach (int r in MirrorQuality.Rates)
            {
                var item = new MenuItem { Header = r == 0 ? $"{Words.T("Auto")} ({own} fps)" : $"{r} fps", IsCheckable = true, IsChecked = UiSettings.MirrorFps == r };
                item.Click += (_, _) => UiSettings.MirrorFps = r;
                fps.Items.Add(item);
            }
            menu.Items.Add(res); menu.Items.Add(fps);
            menu.IsOpen = true;
        }

        private void OnQualityChanged() => Dispatcher.BeginInvoke(() => { _session.DisplayHz = HzHere(); _session.Resolution = UiSettings.MirrorResolution; _session.ChosenFps = UiSettings.MirrorFps; AskForSize(); _session.QualityChanged(); });

        /// <summary>The refresh rate of the display this window is on, 0 when unknown.</summary>
        private int HzHere()
        {
            try
            {
                var hwnd = new System.Windows.Interop.WindowInteropHelper(this).Handle;
                var mi = new NativeMethods.MONITORINFOEX { cbSize = Marshal.SizeOf<NativeMethods.MONITORINFOEX>() };
                if (hwnd != IntPtr.Zero && NativeMethods.GetMonitorInfo(MonitorFromWindow(hwnd, 2 /* nearest */), ref mi))
                    return WindowsMirrorPlatform.RefreshRate(mi.szDevice ?? "");
            }
            catch { }
            return 0;
        }

        /// <summary>The other computer's displays, numbered left to right as they stand there.</summary>
        private void ShowDisplayMenu()
        {
            var menu = new ContextMenu { PlacementTarget = this };
            int n = 0;
            foreach (var d in _state.Displays)
            {
                string size = d.W > 0 && d.H > 0 ? $"{d.W} × {d.H}" : "";
                var item = new MenuItem
                {
                    // A TextBlock, so an underscore in a monitor's name is not taken for a shortcut key.
                    Header = new TextBlock { Text = $"{++n}   {(d.Name.Length > 0 ? d.Name : Words.T("Display"))}" },
                    InputGestureText = size, IsCheckable = true, IsChecked = d.Id == _state.DisplayId,
                };
                item.Click += (_, _) => _session.ShowDisplay(d.Id);
                menu.Items.Add(item);
            }
            menu.IsOpen = true;
        }
        private void ShowKeyboardMenu()
        {
            var menu = new ContextMenu { PlacementTarget = this };
            var capture = new MenuItem { Header = Words.T("Capture keyboard in full screen"), IsCheckable = true, IsChecked = UiSettings.CaptureKeyboard };
            capture.Click += (_, _) => UiSettings.CaptureKeyboard = capture.IsChecked;
            var home = new MenuItem { Header = Words.T("Shortcuts like this PC"), IsCheckable = true, IsChecked = UiSettings.ShortcutsLikeThisPc };
            home.Click += (_, _) => UiSettings.ShortcutsLikeThisPc = true;
            var printed = new MenuItem { Header = Words.T("Keys as printed"), IsCheckable = true, IsChecked = !UiSettings.ShortcutsLikeThisPc };
            printed.Click += (_, _) => UiSettings.ShortcutsLikeThisPc = false;
            var cad = new MenuItem { Header = Words.T("Send Ctrl+Alt+Del") };
            cad.Click += (_, _) =>
            {
                if (!CanControl) return;
                // To a Mac this is Force Quit (⌥⌘Esc); a PC gets the real thing.
                int[] keys = _peer.Platform == "macos" ? new[] { KeyChords.LAlt, KeyChords.LGui, 0x29 } : new[] { KeyChords.LCtrl, KeyChords.LAlt, 0x4C };
                foreach (int k in keys) Send(new JsonObject { ["t"] = "key", ["hid"] = k, ["down"] = true, ["mods"] = 0 });
                for (int i = keys.Length - 1; i >= 0; i--) Send(new JsonObject { ["t"] = "key", ["hid"] = keys[i], ["down"] = false, ["mods"] = 0 });
            };
            if (_peer.Platform == "macos") cad.Header = Words.T("Send Force Quit (⌥⌘Esc)");
            var guide = new MenuItem { Header = Words.T("Keyboard guide…") };
            guide.Click += (_, _) => ShowKeyboardGuide();
            menu.Items.Add(capture); menu.Items.Add(new Separator()); menu.Items.Add(home); menu.Items.Add(printed);
            menu.Items.Add(new Separator()); menu.Items.Add(cad); menu.Items.Add(guide);
            menu.IsOpen = true;
        }

        private void UpdateMaxButton()
        {
            if (_maxButton == null) return;
            if (_maxButton.Content is TextBlock t) t.Text = _restore == null ? "\uE740" : "\uE73F";
            string label = _restore == null ? Words.T("Maximise") : Words.T("Restore");
            _maxButton.ToolTip = label;
            AutomationProperties_SetName(_maxButton, label);
        }

        private void FitMaximized()
        {
            var a = WorkAreaHere();
            var (x, y, w, h) = MirrorWindowGeometry.Maximized(_aspect, a.X, a.Y, a.Width, a.Height);
            Place(new Rect(x, y, w, h));
        }

        private void Place(Rect to)
        {
            _adjusting = true;
            Left = to.X; Top = to.Y; Width = to.Width; Height = to.Height;
            _adjusting = false;
            _phone.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(0.6, 1, TimeSpan.FromMilliseconds(160)));
        }

        private void SetEdge(bool on)
        {
            _edge = on;
            _root.RowDefinitions[0].Height = new GridLength(on ? 0 : BarHeight);
            _root.RowDefinitions[1].Height = new GridLength(on ? 0 : Gap);
            Grid.SetRow(_bar, on ? 2 : 0);
            Panel.SetZIndex(_bar, on ? 10 : 0);
            _bar.VerticalAlignment = on ? VerticalAlignment.Top : VerticalAlignment.Center;
            _bar.Margin = new Thickness(0, on ? 6 : 0, 0, 0);
            ShowFloatingBar(!on);
        }

        private void ShowFloatingBar(bool show)
        {
            var want = show ? Visibility.Visible : Visibility.Collapsed;
            if (_bar.Visibility != want) _bar.Visibility = want;
        }

        /// <summary>The work area of the monitor this window is on, in DIPs.</summary>
        private Rect WorkAreaHere()
        {
            try
            {
                var hwnd = new System.Windows.Interop.WindowInteropHelper(this).Handle;
                var mi = new NativeMethods.MONITORINFOEX { cbSize = Marshal.SizeOf<NativeMethods.MONITORINFOEX>() };
                if (hwnd != IntPtr.Zero && NativeMethods.GetMonitorInfo(MonitorFromWindow(hwnd, 2 /* nearest */), ref mi))
                {
                    var m = PresentationSource.FromVisual(this)?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;
                    return new Rect(m.Transform(new Point(mi.rcWork.left, mi.rcWork.top)), m.Transform(new Point(mi.rcWork.right, mi.rcWork.bottom)));
                }
            }
            catch { }
            return SystemParameters.WorkArea;
        }

        /// <summary>Resizing by hand ends maximised mode (the bar comes back above the picture).</summary>
        private IntPtr SizeHook(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
        {
            if (msg == WM_ENTERSIZEMOVE) _sizeAtStart = new Size(Width, Height);
            else if (msg == WM_EXITSIZEMOVE && _restore != null
                     && (Math.Abs(Width - _sizeAtStart.Width) > 1 || Math.Abs(Height - _sizeAtStart.Height) > 1))
            {
                _restore = null;
                SetEdge(false);
                _adjusting = true;
                Height = Math.Round(Width / _aspect + Chrome);
                var a = WorkAreaHere();
                if (Top + Height > a.Bottom) Top = Math.Max(a.Top, a.Bottom - Height);
                _adjusting = false;
                UpdateMaxButton();
            }
            return IntPtr.Zero;
        }

        private readonly ArrivalPacer _pacer = new();
        private readonly Queue<(double At, int W, int H, int Stride, byte[] Px)> _paced = new();
        private static double Clock() => System.Diagnostics.Stopwatch.GetTimestamp() / (double)System.Diagnostics.Stopwatch.Frequency;

        /// <summary>Once per WPF frame: the newest picture whose moment has come (older ones are skipped).</summary>
        private void OnRenderTick(object? sender, EventArgs e)
        {
            (double At, int W, int H, int Stride, byte[] Px)? pick = null;
            double now = Clock() + 0.004; // the tick runs a little before the frame reaches the screen
            lock (_paced)
            {
                while (_paced.Count > 0 && _paced.Peek().At <= now) pick = _paced.Dequeue();
            }
            if (pick is { } f) ShowFrame(f.W, f.H, f.Stride, f.Px);
        }

        private readonly System.Windows.Threading.DispatcherTimer _sizeSettled = new() { Interval = TimeSpan.FromMilliseconds(350) };

        /// <summary>The picture exactly as large as it is shown: pixel for pixel, as over a cable.</summary>
        private void AskForSize()
        {
            var dpi = VisualTreeHelper.GetDpi(this);
            double w = _picture.ActualWidth, h = _picture.ActualHeight;
            if (w < 50 || h < 50) return;
            _session.DisplayHz = HzHere(); _session.Resolution = UiSettings.MirrorResolution; _session.ChosenFps = UiSettings.MirrorFps;
            // What is still unknown is its shape: the longer side may be what limits it, so room is left on the other one.
            _session.Want((int)Math.Round(w * dpi.DpiScaleX), (int)Math.Round(h * dpi.DpiScaleY));
        }

        private void FitPixels(int w, int h)
        {
            var dpi = VisualTreeHelper.GetDpi(this);
            double pw = _picture.ActualWidth * dpi.DpiScaleX, ph = _picture.ActualHeight * dpi.DpiScaleY;
            // A pixel or two of rounding would blur every letter: then it is shown as it is.
            var s = Math.Abs(pw - w) <= 3 && Math.Abs(ph - h) <= 3 ? Stretch.None : Stretch.Uniform;
            if (_image.Stretch != s) { _image.Stretch = s; RenderOptions.SetBitmapScalingMode(_image, s == Stretch.None ? BitmapScalingMode.NearestNeighbor : BitmapScalingMode.HighQuality); }
        }

        private void ShowFrame(int w, int h, int stride, byte[] px)
        {
            FitPixels(w, h);
            if (_bitmap == null || _bitmap.PixelWidth != w || _bitmap.PixelHeight != h)
            {
                var dpi = VisualTreeHelper.GetDpi(this);
                _bitmap = new WriteableBitmap(w, h, 96 * dpi.DpiScaleX, 96 * dpi.DpiScaleY, PixelFormats.Bgra32, null);
                _image.Source = _bitmap;
            }
            _bitmap.WritePixels(new Int32Rect(0, 0, w, h), px, stride, 0);
        }

        // ---------------------------------------------------------------- input

        private bool CanControl => _state.Phase == PhoneMirrorPhase.Streaming && _state.HasPicture && _state.Control;

        private void Send(JsonObject m)
        {
            // A Pro mirroring session takes the window's input (8.9); otherwise the phone app does.
            if (Phone.ProMirror.Input(_peer.Id, m)) return;
            PeerBus.Send(_peer.Id, m);
        }

        private void SendAction(string name)
        {
            if (!CanControl) { ViewOnlyHint(); return; }
            Send(new JsonObject { ["t"] = "action", ["name"] = name });
        }

        private void ViewOnlyHint()
        {
            if (_state.Phase == PhoneMirrorPhase.Streaming && _state.HasPicture && !_state.Control && _peer.Platform != "ios")
                Flash(Words.T("Turn on AirBridge Universal Control on the phone to control it"));
        }

        private (double x, double y) Point(MouseEventArgs e)
        {
            var p = e.GetPosition(_picture);
            return PhoneMirrorGeometry.Normalize(p.X, p.Y, _picture.ActualWidth, _picture.ActualHeight);
        }

        private void SendAbs((double x, double y) p)
        {
            _lastAbs = Environment.TickCount64;
            Send(new JsonObject { ["t"] = "ptr_abs", ["x"] = p.x, ["y"] = p.y });
        }

        private void OnDown(object sender, MouseButtonEventArgs e)
        {
            Focus();
            if (_keysSuspended) { _keysSuspended = false; UpdateCapture(); } // a click takes the keyboard again
            if (!CanControl) { ViewOnlyHint(); return; }
            _picture.CaptureMouse();
            SendAbs(Point(e));
            Send(new JsonObject { ["t"] = "ptr_btn", ["b"] = 0, ["down"] = true });
            _buttonDown = true;
            e.Handled = true;
        }

        private void OnMove(object sender, MouseEventArgs e)
        {
            var pos = e.GetPosition(_picture);
            if (CanControl && _state.CursorShape is string shape)
            {
                // A computer says which cursor it shows right now: this PC's own pointer takes that shape.
                _picture.Cursor = CursorFor(shape);
                _pointer.Visibility = Visibility.Collapsed;
            }
            else if (CanControl)
            {
                _picture.Cursor = Cursors.None;
                _pointer.Visibility = Visibility.Visible;
                Canvas.SetLeft(_pointer, pos.X - _pointer.Width / 2);
                Canvas.SetTop(_pointer, pos.Y - _pointer.Height / 2);
            }
            else { _picture.Cursor = Cursors.Arrow; _pointer.Visibility = Visibility.Collapsed; }
            // ≤ 120 moves/s (§8.2).
            if (_buttonDown && Environment.TickCount64 - _lastAbs >= 8) SendAbs(Point(e));
        }

        /// <summary>§8.7 <c>mirror_cursor</c> shapes as Windows cursors.</summary>
        private static Cursor CursorFor(string shape) => shape switch
        {
            "text" => Cursors.IBeam,
            "pointer" => Cursors.Hand,
            "wait" => Cursors.Wait,
            "progress" => Cursors.AppStarting,
            "crosshair" => Cursors.Cross,
            "move" or "grab" or "grabbing" => Cursors.SizeAll,
            "not-allowed" => Cursors.No,
            "ew-resize" => Cursors.SizeWE,
            "ns-resize" => Cursors.SizeNS,
            "nwse-resize" => Cursors.SizeNWSE,
            "nesw-resize" => Cursors.SizeNESW,
            _ => Cursors.Arrow,
        };

        private void OnUp(object sender, MouseButtonEventArgs e)
        {
            if (!_buttonDown) return;
            SendAbs(Point(e));
            Send(new JsonObject { ["t"] = "ptr_btn", ["b"] = 0, ["down"] = false });
            _buttonDown = false;
            _picture.ReleaseMouseCapture();
            e.Handled = true;
        }

        private void OnWheel(object sender, MouseWheelEventArgs e)
        {
            if (!CanControl || _buttonDown) return;
            SendAbs(Point(e));
            var d = PhoneMirrorGeometry.Wheel(0, e.Delta, _picture.ActualWidth, _state.DisplayW);
            Send(new JsonObject { ["t"] = "ptr_scroll", ["dx"] = d.dx, ["dy"] = d.dy, ["px"] = d.px });
            e.Handled = true;
        }

        private static int Mods()
        {
            int m = 0;
            var k = Keyboard.Modifiers;
            if ((k & ModifierKeys.Shift) != 0) m |= 1;
            if ((k & ModifierKeys.Control) != 0) m |= 2;
            if ((k & ModifierKeys.Alt) != 0) m |= 4;
            if ((k & ModifierKeys.Windows) != 0) m |= 8;
            if (Keyboard.IsKeyToggled(Key.CapsLock)) m |= 16;
            return m;
        }

        private void OnKeyDown(object sender, KeyEventArgs e)
        {
            var key = e.Key == Key.System ? e.SystemKey : e.Key;
            if (PhoneMirrorHub.IsComputer(_peer))
            {
                e.Handled = true;
                if (!CanControl) { ViewOnlyHint(); return; }
                int cvk = KeyInterop.VirtualKeyFromKey(key);
                ComputerKey(KeyMap.ToHid((uint)cvk, 0, KeyMap.IsExtendedVk(cvk)), true, e.IsRepeat);
                return;
            }
            bool ctrl = (Keyboard.Modifiers & ModifierKeys.Control) != 0;
            if (ctrl && key == Key.W) { Close(); e.Handled = true; return; }
            if (ctrl && key == Key.D1) { SendAction("home"); e.Handled = true; return; }
            if (ctrl && key == Key.D2) { SendAction("recents"); e.Handled = true; return; }
            e.Handled = true;
            if (!CanControl) { ViewOnlyHint(); return; }
            int vk = KeyInterop.VirtualKeyFromKey(key);
            // Volume, mute and the media keys work the phone, not this PC (#53); volume steps on while held.
            if (KeyMap.ConsumerAction((uint)vk) is string action)
            {
                if (!e.IsRepeat || action.StartsWith("vol", StringComparison.Ordinal)) SendAction(action);
                return;
            }
            int hid = KeyMap.ToHid((uint)vk, 0, KeyMap.IsExtendedVk(vk));
            if (hid == 0) return;
            int mods = Mods();
            var msg = new JsonObject { ["t"] = "key", ["hid"] = hid, ["down"] = true, ["mods"] = mods };
            if (e.IsRepeat) msg["rep"] = true;
            string? text = (mods & (2 | 8)) == 0 ? TextFor((uint)vk) : null;
            if (text != null)
            {
                msg["text"] = text;
                if (!_state.Typing) Flash(Words.T("Turn on AirBridge Typing & Clipboard on the phone to type here"));
            }
            _heldHids.Add(hid);
            Send(msg);
        }

        private void OnKeyUp(object sender, KeyEventArgs e)
        {
            var key = e.Key == Key.System ? e.SystemKey : e.Key;
            int vk = KeyInterop.VirtualKeyFromKey(key);
            int hid = KeyMap.ToHid((uint)vk, 0, KeyMap.IsExtendedVk(vk));
            e.Handled = true;
            if (PhoneMirrorHub.IsComputer(_peer)) { ComputerKey(hid, false, false); return; }
            if (hid == 0 || !_heldHids.Remove(hid)) return;
            Send(new JsonObject { ["t"] = "key", ["hid"] = hid, ["down"] = false, ["mods"] = Mods() });
        }

        [DllImport("user32.dll")]
        private static extern bool GetKeyboardState(byte[] lpKeyState);

        /// <summary>Character(s) the key produces with the current layout and modifiers, if printable.</summary>
        private static string? TextFor(uint vk)
        {
            try
            {
                var state = new byte[256];
                if (!GetKeyboardState(state)) return null;
                var buf = new char[8];
                // Flag 4: don't change the keyboard state (dead keys stay pending for the real input).
                int n = NativeMethods.ToUnicodeEx(vk, NativeMethods.MapVirtualKey(vk, 0), state, buf, buf.Length, 4, NativeMethods.GetKeyboardLayout(0));
                if (n <= 0) return null;
                var s = new string(buf, 0, n);
                foreach (char c in s) if (c < 0x20 || c == 0x7F) return null;
                return s;
            }
            catch { return null; }
        }

        /// <summary>Focus lost, window closing, control gone: everything held comes back up on the phone.</summary>
        private void ReleaseAll()
        {
            if (_buttonDown)
            {
                _buttonDown = false;
                Send(new JsonObject { ["t"] = "ptr_btn", ["b"] = 0, ["down"] = false });
                if (_picture.IsMouseCaptured) _picture.ReleaseMouseCapture();
            }
            foreach (int hid in _heldHids) Send(new JsonObject { ["t"] = "key", ["hid"] = hid, ["down"] = false, ["mods"] = 0 });
            _heldHids.Clear();
            if (PhoneMirrorHub.IsComputer(_peer)) ReleaseComputerKeys();
        }
    }
}
