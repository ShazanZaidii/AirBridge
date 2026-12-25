using System;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using AirBridge.Input;
using System.Windows.Automation;
using System.Threading;
using AirBridge.Net;
using AirBridge.Net.Link;
using QRCoder;

namespace AirBridge
{
    public partial class TrayPopupControl : UserControl
    {
        private string? _qrData;
        private int _refreshQueued;
        private bool _addOpen, _addTouched;

        /// <summary>The popup (or window) asks its host to close it.</summary>
        public event Action? RequestClose;
        /// <summary>True inside a normal window: no "open in a window" button.</summary>
        public bool Embedded { get; set; }

        public TrayPopupControl()
        {
            InitializeComponent();
            Loaded += (_, _) =>
            {
                OpenWindowButton.Visibility = Embedded ? Visibility.Collapsed : Visibility.Visible;
                if (Embedded)
                {
                    // In a window there is room: Settings sits beside the devices instead of taking their place.
                    Pages.Margin = new Thickness(24, 18, 24, 18);
                    HomeColumn.Width = new GridLength(1, GridUnitType.Star);
                    SettingsColumn.Width = new GridLength(1.15, GridUnitType.Star);
                    Grid.SetColumn(SettingsPanel, 1);
                    SettingsPanel.Visibility = Visibility.Visible;
                    SettingsPanel.Margin = new Thickness(32, 0, 0, 0);
                    BackButton.Visibility = Visibility.Collapsed;
                    SettingsToggle.Visibility = Visibility.Collapsed;
                }
                App.Peers?.Secrets.OnQrShown();
                App.Peers?.Discovery.Boost();
                Refresh();
                _ = CheckFirewallAsync();
            };
            Unloaded += (_, _) => Detach();
            if (App.Peers != null)
            {
                App.Peers.StateChanged += QueueRefresh;
                App.Peers.TransfersChanged += QueueRefresh;
            }
            AirBridge.AirWeb.AirWebHost.StateChanged += QueueRefresh;
            App.PairRequestsChanged += QueueRefresh;
            Phone.PhoneUnlocker.Changed += QueueRefresh;
            Update.Updater.Changed += QueueUpdate;
            UpdateSwitch.IsChecked = UiSettings.UpdateCheck;
            LanguageNow.Text = LanguageName(Words.Chosen);
            UpdateSwitch.Click += (_, _) =>
            {
                UiSettings.UpdateCheck = UpdateSwitch.IsChecked == true;
                if (UiSettings.UpdateCheck) _ = Update.Updater.Look(); else Update.Updater.Later();
            };
            UpdateCheckRow.Visibility = Update.Updater.Can ? Visibility.Visible : Visibility.Collapsed;
            UpdateCheckStatus.Text = "AirBridge " + Protocol.AppVersion;
            UpdateCheckButton.Click += async (_, _) =>
            {
                UpdateCheckButton.IsEnabled = false;
                UpdateCheckStatus.Text = Words.T("Looking…");
                UpdateCheckStatus.Text = await Update.Updater.Check(); // back on this thread
                UpdateCheckButton.IsEnabled = true;
            };
            ShowUpdate();
        }

        private static string LanguageName(string code) => code.Length == 0 ? Words.T("Same as Windows") : Words.Choices.First(x => x.Code == code).Name;

        // ------------------------------------------------------------------ Settings › Language
        // A page of its own in place of Settings: the search box has the keyboard at once, ↑ ↓ move, Enter takes the language,
        // Esc goes back. The search knows every name a language goes by (LanguageSearch).

        /// <summary>One row: the language's own name, and under it its name in the language the app is shown in now.</summary>
        private sealed class LangItem
        {
            public string Code { get; init; } = "";
            public string Name { get; init; } = "";
            public string Sub { get; init; } = "";
            public FontWeight Weight { get; init; } = FontWeights.Normal;
            public Visibility SubVisibility => Sub.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            public Visibility CheckVisibility { get; init; } = Visibility.Collapsed;
        }

        private void ChangeLanguage_Click(object sender, RoutedEventArgs e) => ShowLanguagePage(true);

        private void LanguageBack_Click(object sender, RoutedEventArgs e) => ShowLanguagePage(false);

        private void ShowLanguagePage(bool open)
        {
            // In a window, Settings sits in the second column: the language page takes its place there.
            Grid.SetColumn(LanguagePanel, Grid.GetColumn(SettingsPanel));
            LanguagePanel.Margin = SettingsPanel.Margin;
            LanguagePanel.Visibility = open ? Visibility.Visible : Visibility.Collapsed;
            SettingsPanel.Visibility = open ? Visibility.Collapsed : Visibility.Visible;
            Enter(open ? LanguagePanel : SettingsPanel, open ? 14 : -14);
            if (open)
            {
                LanguageSearchBox.Text = "";
                FillLanguages();
                Dispatcher.BeginInvoke(new Action(() => { LanguageSearchBox.Focus(); Keyboard.Focus(LanguageSearchBox); }), System.Windows.Threading.DispatcherPriority.Input);
            }
            else LanguageButton.Focus();
        }

        private void FillLanguages()
        {
            string query = LanguageSearchBox.Text;
            string system = Words.T("Same as Windows"), ui = Words.Code;
            var items = LanguageSearch.Filter(Words.Choices.Select(c => c.Code), query, system).Select(c =>
            {
                string own = c.Length == 0 ? system : Words.Choices.First(x => x.Code == c).Name;
                string? sub = c.Length == 0 ? null : LanguageSearch.NameIn(c, ui);
                // Every language has its second line, also the one whose name is the same in it (#69): the rows stay alike.
                bool chosen = c == Words.Chosen;
                return new LangItem { Code = c, Name = own, Sub = sub ?? "", Weight = chosen ? FontWeights.SemiBold : FontWeights.Normal,
                                      CheckVisibility = chosen ? Visibility.Visible : Visibility.Collapsed };
            }).ToList();
            LanguageList.ItemsSource = items;
            LanguageList.Visibility = items.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            LanguageNone.Visibility = items.Count > 0 ? Visibility.Collapsed : Visibility.Visible;
            LanguageNone.Text = Words.T("No language matches “{0}”", query.Trim());
            LanguageSearchHint.Visibility = query.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            LanguageList.SelectedIndex = items.Count == 0 ? -1 : query.Trim().Length == 0 ? Math.Max(0, items.FindIndex(x => x.Code == Words.Chosen)) : 0;
            if (LanguageList.SelectedItem != null) LanguageList.ScrollIntoView(LanguageList.SelectedItem);
        }

        private void LanguageSearch_TextChanged(object sender, TextChangedEventArgs e) { if (LanguagePanel.Visibility == Visibility.Visible) FillLanguages(); }

        private void LanguageSearch_PreviewKeyDown(object sender, KeyEventArgs e)
        {
            int n = LanguageList.Items.Count;
            switch (e.Key)
            {
                case Key.Down when n > 0: LanguageList.SelectedIndex = Math.Min(LanguageList.SelectedIndex + 1, n - 1); break;
                case Key.Up when n > 0: LanguageList.SelectedIndex = Math.Max(LanguageList.SelectedIndex - 1, 0); break;
                case Key.Enter: if (LanguageList.SelectedItem is LangItem it) PickLanguage(it.Code); break;
                case Key.Escape: ShowLanguagePage(false); break;
                default: return;
            }
            if (LanguageList.SelectedItem != null) LanguageList.ScrollIntoView(LanguageList.SelectedItem);
            e.Handled = true;
        }

        private void LanguageList_KeyDown(object sender, KeyEventArgs e)
        {
            if (e.Key == Key.Enter && LanguageList.SelectedItem is LangItem it) { PickLanguage(it.Code); e.Handled = true; }
            else if (e.Key == Key.Escape) { ShowLanguagePage(false); e.Handled = true; }
        }

        private void LanguageList_Click(object sender, MouseButtonEventArgs e)
        {
            for (var d = e.OriginalSource as DependencyObject; d != null && d != LanguageList; d = VisualTreeHelper.GetParent(d))
                if (d is ListBoxItem { DataContext: LangItem it }) { PickLanguage(it.Code); return; }
        }

        private void PickLanguage(string code)
        {
            if (code == Words.Chosen) { ShowLanguagePage(false); return; }
            // Every window is drawn again in the new language (App.OnLanguage); this one comes back with it.
            Dispatcher.BeginInvoke(new Action(() => Words.Chosen = code));
        }

        private void QueueUpdate() => Dispatcher.BeginInvoke(new Action(ShowUpdate));

        private ProgressBar? _updateBar;

        /// <summary>"AirBridge 3.5 is ready": a small card above everything else, gone with its ✕ until the next start.</summary>
        private void ShowUpdate()
        {
            var s = Update.Updater.Now;
            if (s.Phase == Update.Updater.Phase.Loading && _updateBar != null) { _updateBar.Value = s.Part; return; }
            _updateBar = null;
            if (s.Phase == Update.Updater.Phase.None || s.Release == null) { UpdatePanel.Content = null; return; }
            var sp = new StackPanel();
            var head = new DockPanel();
            var x = new Button { Content = "\uE711", Style = St("AB.Button.Icon"), FontSize = 10, Width = 26, Height = 26, MinHeight = 26, Margin = new Thickness(6, -6, -8, -4), ToolTip = Words.T("Not now") };
            System.Windows.Automation.AutomationProperties.SetName(x, Words.T("Not now"));
            x.Click += (_, _) => Update.Updater.Later();
            DockPanel.SetDock(x, Dock.Right);
            if (s.Phase != Update.Updater.Phase.Installing) head.Children.Add(x);
            head.Children.Add(new TextBlock
            {
                Style = St("AB.Text"), FontWeight = FontWeights.SemiBold,
                Text = s.Phase switch
                {
                    Update.Updater.Phase.Loading => Words.T("Getting AirBridge {0}", s.Release.Version),
                    Update.Updater.Phase.Installing => Words.T("Installing AirBridge {0}. It opens again by itself.", s.Release.Version),
                    Update.Updater.Phase.Failed => Words.T("The update didn't work"),
                    _ => Words.T("AirBridge {0} is ready", s.Release.Version),
                },
            });
            sp.Children.Add(head);
            string text = s.Phase == Update.Updater.Phase.Failed ? s.Why : s.Phase == Update.Updater.Phase.Ready ? s.Release.Notes : "";
            if (text.Length > 0) sp.Children.Add(new TextBlock { Text = text, Style = St("AB.Text.Caption"), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 4, 0, 0) });
            if (s.Phase == Update.Updater.Phase.Loading)
                sp.Children.Add(_updateBar = new ProgressBar { Style = St("AB.Progress"), Maximum = 1, Value = s.Part, Margin = new Thickness(0, 10, 0, 2) });
            else if (s.Phase != Update.Updater.Phase.Installing)
            {
                var go = new Button { Content = s.Phase == Update.Updater.Phase.Failed ? Words.T("Try again") : Words.T("Update ({0} MB)", s.Release.Size / 1048576), Style = St("AB.Button.Primary"), MinHeight = 30, Padding = new Thickness(14, 0, 14, 0), Margin = new Thickness(0, 10, 0, 0), HorizontalAlignment = HorizontalAlignment.Left };
                go.Click += (_, _) => _ = Update.Updater.Update();
                sp.Children.Add(go);
            }
            UpdatePanel.Content = new Border { Background = Res("AB.Fill"), BorderBrush = Res("AB.Border"), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(12), Padding = new Thickness(14, 12, 14, 14), Margin = new Thickness(0, 0, 0, 12), Child = sp };
        }

        /// <summary>Lets go of the services' events, so a thrown-away popup can be freed (it is built on demand).</summary>
        public void Detach()
        {
            if (App.Peers != null) { App.Peers.StateChanged -= QueueRefresh; App.Peers.TransfersChanged -= QueueRefresh; }
            AirBridge.AirWeb.AirWebHost.StateChanged -= QueueRefresh;
            App.PairRequestsChanged -= QueueRefresh;
            Phone.PhoneUnlocker.Changed -= QueueRefresh;
            Update.Updater.Changed -= QueueUpdate;
        }

        /// <summary>Any thread: coalesces bursts into one refresh on the dispatcher.</summary>
        private void QueueRefresh()
        {
            if (Interlocked.Exchange(ref _refreshQueued, 1) == 1) return;
            Dispatcher.BeginInvoke(new Action(() => { Interlocked.Exchange(ref _refreshQueued, 0); Refresh(); }));
        }

        private Brush Res(string key) => (Brush)FindResource(key);
        private Style St(string key) => (Style)FindResource(key);

        private async System.Threading.Tasks.Task CheckFirewallAsync()
        {
            try
            {
                var ok = await FirewallHelper.IsConfiguredAsync();
                if (!IsLoaded) return;
                FirewallBand.Visibility = ok == false ? Visibility.Visible : Visibility.Collapsed;
            }
            catch { }
        }

        private void Refresh()
        {
            var peers = App.Peers;
            if (peers == null) return;
            if (!IsLoaded && !IsVisible) { /* first paint happens in Loaded */ }

            bool online = peers.Port != 0 && peers.BestAddress != null;
            DeviceNameText.Text = online ? $"{peers.BestAddress}:{peers.Port}" : peers.Port == 0 ? Words.T("Starting…") : Words.T("No network");
            NetGlyph.Visibility = online ? Visibility.Visible : Visibility.Collapsed;
            var mirrorable = MirrorablePhones();
            MirrorTile.IsEnabled = mirrorable.Count > 0;
            // Only TVs to show (#52): say TV.
            bool tvs = mirrorable.Count > 0 && mirrorable.All(x => UiSettings.IsTv(x.Id));
            MirrorLabel.Text = tvs ? Words.T("Mirror TV") : Words.T("Mirror phone");
            MirrorGlyph.Text = tvs ? "\uE7F4" : "\uE8EA";
            System.Windows.Automation.AutomationProperties.SetName(MirrorTile, MirrorLabel.Text);
            MirrorTile.ToolTip = !MirrorTile.IsEnabled ? Words.T("Connect a phone to mirror it")
                : tvs ? Words.T("Show the TV's screen in a window") : Words.T("Show your phone's screen in a window");
            if (RenameEdit.Visibility != Visibility.Visible) RenameName.Text = peers.Identity.Name;
            var aw = AirBridge.AirWeb.AirWebHost.Session;
            AirWebRow.Visibility = aw != null ? Visibility.Visible : Visibility.Collapsed;
            if (aw != null) { int n = aw.Peers.Count; AirWebRowSub.Text = n == 0 ? Words.T("No one connected yet") : n == 1 ? Words.T("1 device connected") : Words.T("{0} devices connected", n); }
            int unseen = Phone.PhoneNotifHub.Unseen;
            bool anyPhoneNotifs = Phone.PhoneNotifHub.SourcePhones().Count > 0 || Phone.PhoneNotifHub.Store.Count > 0;
            PhoneNotifsText.Text = unseen > 0 ? Words.T("{0} new", unseen) : Words.T("Notifications");
            PhoneNotifsButton.IsEnabled = anyPhoneNotifs;
            AirWebDot.Visibility = AirBridge.AirWeb.AirWebHost.IsOn ? Visibility.Visible : Visibility.Collapsed;

            DropShelfSwitch.IsChecked = AirBridge.Drop.DropSettings.ShelfEnabled;
            AutoHideSwitch.IsChecked = AirBridge.Drop.DropSettings.AutoHideFinished;
            PreviewSwitch.IsChecked = UiSettings.SpacePreview;
            NotifsSwitch.IsChecked = Phone.PhoneSettings.ShowNotifs;
            CallsSwitch.IsChecked = Phone.PhoneSettings.ShowCalls;
            RingModeText.Text = Phone.PhoneSettings.RingMode switch
            {
                Phone.RingMode.Always => Words.T("Always"),
                Phone.RingMode.Never => Words.T("Never"),
                _ => Words.T("Smart"),
            };
            RingRow.Visibility = Phone.PhoneSettings.ShowCalls ? Visibility.Visible : Visibility.Collapsed;
            TalkSwitch.IsChecked = Phone.PhoneSettings.TalkHere;
            IPhoneSwitch.IsChecked = Phone.PhoneSettings.IPhoneAlerts;
            IPhoneRow.Visibility = App.Peers?.PairedPeers().Any(p => p.Plat == "ios") == true ? Visibility.Visible : Visibility.Collapsed;
            TalkRow.Visibility = Phone.PhoneSettings.ShowCalls && Phone.CallAudio.Supported ? Visibility.Visible : Visibility.Collapsed;
            UnlockOnCrossRow.Visibility = Phone.PhoneUnlocker.IsAvailable ? Visibility.Visible : Visibility.Collapsed;
            UnlockOnCrossSwitch.IsChecked = UiSettings.UnlockOnCross;
            ForgetInactiveSwitch.IsChecked = UiSettings.ForgetInactiveAfter30Days;
            StartupRow.Visibility = Startup.Supported ? Visibility.Visible : Visibility.Collapsed;
            if (Startup.Supported) StartupSwitch.IsChecked = Startup.Enabled;
            GlassRow.Visibility = UiKit.GlassSupported ? Visibility.Visible : Visibility.Collapsed;
            GlassSwitch.IsChecked = UiSettings.Glass;
            CaptureKeysSwitch.IsChecked = UiSettings.CaptureKeyboard;
            HomeKeysSwitch.IsChecked = UiSettings.ShortcutsLikeThisPc;

            // control / lease status
            string? control = peers.ControlStatus;
            ControlBand.Visibility = control == null ? Visibility.Collapsed : Visibility.Visible;
            ControlText.Text = control ?? "";

            PairPanel.Children.Clear();
            foreach (var a in App.PairRequests) PairPanel.Children.Add(BuildPairCard(a));

            // devices
            PeersPanel.Children.Clear();
            var paired = peers.PairedPeers();
            var joinCapable = peers.Peers().Where(x => x.Caps.Contains(LinkWire.CapJoin)).Select(x => x.Id).ToHashSet();
            if (paired.Count == 0)
                PeersPanel.Children.Add(new TextBlock { Text = Words.T("No devices yet. Use Add device below."), Style = St("AB.Text.Caption"), Margin = new Thickness(2, 0, 0, 0) });
            foreach (var p in paired.OrderByDescending(x => x.Connected).ThenBy(x => x.Name, StringComparer.CurrentCultureIgnoreCase))
                PeersPanel.Children.Add(BuildPeerRow(p, p.Id == peers.ControlPeerId, peers.Links.StatusFor(p.Id), joinCapable.Contains(p.Id)));
            if (peers.PendingStaleOffer is { } offer) PeersPanel.Children.Add(BuildStaleBanner(offer, peers));

            // Add a device opens by itself when nothing is paired, and otherwise only when asked.
            if (!_addTouched) _addOpen = paired.Count == 0;
            AddPanel.Visibility = _addOpen ? Visibility.Visible : Visibility.Collapsed;
            if (_addOpen)
            {
                string? uri = peers.PairingUri;
                if (uri == null)
                {
                    QrCodeImage.Source = null;
                    _qrData = null;
                    QrPlaceholder.Text = peers.Port == 0 ? Words.T("Starting…") : Words.T("No network connection");
                    QrPlaceholder.Visibility = Visibility.Visible;
                }
                else if (uri != _qrData)
                {
                    _qrData = uri;
                    QrCodeImage.Source = UiKit.RenderQr(uri, 6);
                    QrPlaceholder.Visibility = Visibility.Collapsed;
                }
                QrCodeImage.Opacity = peers.PairingLocked ? 0.25 : 1;
                LockedText.Visibility = peers.PairingLocked ? Visibility.Visible : Visibility.Collapsed;
                AddressText.Text = online ? $"{peers.BestAddress}:{peers.Port}" : "";
            }
            else { QrCodeImage.Source = null; _qrData = null; } // not kept in memory while closed

            // transfers
            var transfers = peers.Transfers.Snapshot();
            TransfersSection.Visibility = transfers.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
            TransfersPanel.Children.Clear();
            foreach (var t in transfers) TransfersPanel.Children.Add(BuildTransferRow(t));
        }

        /// <summary>A device: its glyph with a presence dot, its name and state, and one "…" menu with everything you can do with it.</summary>
        private UIElement BuildPeerRow(PairedPeerView p, bool hasLease, LinkStatusView link, bool joinCapable)
        {
            if (_forgetting == p.Id) return BuildForgetRow(p);
            var grid = new Grid { Margin = new Thickness(2, 5, 0, 5) };
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var tile = new Grid { Width = 28, Height = 28, VerticalAlignment = VerticalAlignment.Center };
            tile.Children.Add(new TextBlock { Style = St("AB.Glyph"), Text = (string)FindResource(HostDiscoveryWindow.PeerGlyphKey(p.Plat, p.Id)), FontSize = 18, Foreground = p.Connected ? Res("AB.Foreground") : Res("AB.MutedForeground") });
            tile.Children.Add(new Ellipse
            {
                Width = 9, Height = 9, Fill = p.Connected ? Res("AB.Foreground") : Res("AB.Border"), Stroke = Res("AB.Background"), StrokeThickness = 1.5,
                HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom,
            });
            grid.Children.Add(tile);

            if (p.Connected) _connecting.Remove(p.Id);
            bool trying = _connecting.TryGetValue(p.Id, out var since) && DateTime.UtcNow - since < TimeSpan.FromSeconds(12);
            string state = p.Connected ? Words.T("Connected") : trying ? Words.T("Connecting…") : Words.T("Not connected");
            string battery = p.Connected && DeviceBatteryStore.Get(p.Id) is { } b ? $" · {b.Pct}%{(b.Charging ? " charging" : "")}" : "";
            string lease = hasLease ? (" " + Words.T("· Under control")) : "";
            bool linkShown = link.Phase != LinkPhase.Off; // a fast link is only worth a word while there is one
            string fast = linkShown ? (" " + Words.T("· Fast link {0}", link.Text)) : "";
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(11, 0, 6, 0) };
            text.Children.Add(new TextBlock { Text = p.Name, Style = St("AB.Text"), FontSize = 13.5, TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis, Foreground = p.Connected ? Res("AB.Foreground") : Res("AB.MutedForeground") });
            text.Children.Add(new TextBlock
            {
                Text = state + battery + lease + fast, Style = St("AB.Text.Caption"), FontSize = 11.5, TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis,
                ToolTip = link.Phase == LinkPhase.Failed ? LinkFailText(link.Reason) : null,
            });
            Grid.SetColumn(text, 1);
            grid.Children.Add(text);

            var more = IconButton("\uE712", Words.T("Options for {0}", p.Name));
            more.VerticalAlignment = VerticalAlignment.Center;
            more.Click += (_, _) =>
            {
                var menu = PeerMenu(p);
                menu.PlacementTarget = more;
                menu.Placement = PlacementMode.Bottom;
                menu.IsOpen = true;
            };
            Grid.SetColumn(more, 2);
            grid.Children.Add(more);
            var row = new Border { Background = Brushes.Transparent, CornerRadius = new CornerRadius(9), Child = grid };
            row.ContextMenuOpening += (_, _) => row.ContextMenu = PeerMenu(p);
            row.ContextMenu = new ContextMenu();
            AutomationProperties.SetName(row, $"{p.Name}, {state}{(hasLease ? ", " + Words.T("in control") : "")}");
            return row;
        }

        private string? _forgetting;
        private readonly System.Collections.Generic.Dictionary<string, DateTime> _connecting = new();

        /// <summary>"Forget V2404?" in place of its row.</summary>
        private UIElement BuildForgetRow(PairedPeerView p)
        {
            var sp = new StackPanel();
            sp.Children.Add(new TextBlock { Text = Words.T("Forget {0}?", p.Name), Style = St("AB.Text"), FontWeight = FontWeights.SemiBold });
            sp.Children.Add(new TextBlock { Text = Words.T("You can pair it again any time."), Style = St("AB.Text.Caption"), Margin = new Thickness(0, 2, 0, 10) });
            var yes = new Button { Content = Words.T("Forget"), Style = St("AB.Button.Primary"), MinHeight = 30, Padding = new Thickness(14, 0, 14, 0) };
            yes.Click += (_, _) => { _forgetting = null; App.Peers?.Forget(p.Id); Refresh(); };
            var no = new Button { Content = Words.T("Cancel"), Style = St("AB.Button.Secondary"), MinHeight = 30, Padding = new Thickness(12, 0, 12, 0), Margin = new Thickness(8, 0, 0, 0) };
            no.Click += (_, _) => { _forgetting = null; Refresh(); };
            sp.Children.Add(new StackPanel { Orientation = Orientation.Horizontal, Children = { yes, no } });
            return new Border { Background = Res("AB.Fill"), BorderBrush = Res("AB.Hairline"), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(10), Padding = new Thickness(12, 10, 12, 12), Margin = new Thickness(0, 2, 0, 6), Child = sp };
        }

        /// <summary>A device wants to pair: its code and the answer, at the top of the panel.</summary>
        private UIElement BuildPairCard(PairApproval a)
        {
            var sp = new StackPanel();
            sp.Children.Add(new TextBlock { Text = Words.T("{0} wants to pair", a.PeerName), Style = St("AB.Text"), FontWeight = FontWeights.SemiBold });
            sp.Children.Add(new TextBlock { Text = $"{a.Digits[..3]} {a.Digits[3..]}", Style = St("AB.Text.Digits"), FontSize = 30, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, 4, 0, 2) });
            sp.Children.Add(new TextBlock { Text = Words.T("Accept if {0} shows the same code.", a.PeerName), Style = St("AB.Text.Caption"), Margin = new Thickness(0, 0, 0, 10) });
            var yes = new Button { Content = Words.T("Accept"), Style = St("AB.Button.Primary"), MinHeight = 30, Padding = new Thickness(14, 0, 14, 0) };
            var no = new Button { Content = Words.T("Reject"), Style = St("AB.Button.Secondary"), MinHeight = 30, Padding = new Thickness(12, 0, 12, 0), Margin = new Thickness(8, 0, 0, 0) };
            yes.Click += (_, _) => { a.Decide(true); yes.IsEnabled = no.IsEnabled = false; yes.Content = Words.T("Accepted"); };
            no.Click += (_, _) => a.Decide(false);
            sp.Children.Add(new StackPanel { Orientation = Orientation.Horizontal, Children = { yes, no } });
            return new Border { Background = Res("AB.Fill"), BorderBrush = Res("AB.Border"), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(12), Padding = new Thickness(14, 12, 14, 14), Margin = new Thickness(0, 0, 0, 12), Child = sp };
        }

        private ContextMenu PeerMenu(PairedPeerView p)
        {
            var menu = new ContextMenu();
            void Add(string header, Action run) { var m = new MenuItem { Header = header }; m.Click += (_, _) => run(); menu.Items.Add(m); }
            void Line() { if (menu.Items.Count > 0 && menu.Items[^1] is not Separator) menu.Items.Add(new Separator()); }
            var peer = p.Connected ? PeerDirectory.Find(p.Id) : null;
            if (p.Connected && Phone.PhoneUnlocker.CanUnlock(p.Id))
                Add(Words.T("Unlock phone"), () => { ClosePopup(); Phone.PhoneUnlocker.UnlockNow(p.Id, p.Name); });
            if (peer != null && (PhoneMirrorHub.CanMirror(peer) || PhoneMirrorHub.CanShowScreen(peer)))
                Add(PhoneMirrorHub.IsComputer(peer) ? Words.T("Show Screen") : Words.T("Mirror Screen"), () => { ClosePopup(); PhoneMirrorWindows.Show(peer); });
            if (peer != null) Add(Words.T("Send Files…"), PickFiles);
            var clip = new MenuItem { Header = Words.T("Sync Clipboard"), IsCheckable = true, IsChecked = App.Peers?.ClipboardOn(p.Id) == true };
            clip.Click += (_, _) => App.Peers?.SetClipboard(p.Id, clip.IsChecked);
            menu.Items.Add(clip);
            // Pro mirroring (8.9) for phones: set it up, or turn it on/off and forget it.
            if (peer is { Platform: "android" } || (!p.Connected && Phone.ProMirror.Get(p.Id) != null))
            {
                Line();
                string? ip = App.Peers?.ReadySessions().FirstOrDefault(x => x.PeerId == p.Id)?.RemoteAddress?.Replace("::ffff:", "");
                if (Phone.ProMirror.Get(p.Id) is not Phone.ProMirror.Record r) Add(Words.T("Set Up Pro Mirroring…"), () => Phone.ProMirrorSetupWindow.Open(p.Id, p.Name, ip));
                else
                {
                    var toggle = new MenuItem { Header = Words.T("Use Pro Mirroring"), IsCheckable = true, IsChecked = r.Enabled };
                    toggle.Click += (_, _) => Phone.ProMirror.SetEnabled(p.Id, toggle.IsChecked);
                    menu.Items.Add(toggle);
                    Add(Words.T("Set Up Again…"), () => Phone.ProMirrorSetupWindow.Open(p.Id, p.Name, ip));
                    Add(Words.T("Forget Pro Mirroring"), () => Phone.ProMirror.Forget(p.Id));
                }
            }
            Line();
            if (p.Connected) Add(Words.T("Disconnect"), () => App.Peers?.Disconnect(p.Id));
            else Add(Words.T("Connect"), () => { _connecting[p.Id] = DateTime.UtcNow; App.Peers?.ConnectNow(p.Id); Refresh(); });
            Add(Words.T("Forget Device…"), () => { _forgetting = p.Id; Refresh(); }); // asked in the panel itself: a message box would close it
            return menu;
        }

        /// <summary>Entries left behind by earlier installs of a device that is connected now: the user decides, nothing is guessed.</summary>
        private UIElement BuildStaleBanner(PeerService.StaleOffer offer, PeerService peers)
        {
            var box = new Border { Background = Res("AB.Fill"), CornerRadius = new CornerRadius(10), Padding = new Thickness(10, 8, 10, 8), Margin = new Thickness(0, 0, 0, 6) };
            var sp = new StackPanel();
            sp.Children.Add(new TextBlock
            {
                Text = offer.Ids.Count == 1
                    ? Words.T("1 older entry named “{0}” may be an earlier install of this device.", offer.Name)
                    : Words.T("{0} older entries named “{1}” may be earlier installs of this device.", offer.Ids.Count, offer.Name),
                Style = St("AB.Text.Caption"), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 6),
            });
            var buttons = new StackPanel { Orientation = Orientation.Horizontal };
            var remove = new Button { Content = Words.T("Remove old"), Style = St("AB.Button.Secondary"), Margin = new Thickness(0, 0, 8, 0) };
            remove.Click += (_, _) => peers.ResolveStale(remove: true);
            var keep = new Button { Content = Words.T("Keep"), Style = St("AB.Button.Ghost") };
            keep.Click += (_, _) => peers.ResolveStale(remove: false);
            buttons.Children.Add(remove);
            buttons.Children.Add(keep);
            sp.Children.Add(buttons);
            box.Child = sp;
            AutomationProperties.SetName(box, Words.T("Older entries of a device that is connected now"));
            return box;
        }

        /// <summary>User-facing text for §10.1 link_fail reasons.</summary>
        public static string LinkFailText(string? reason) => reason switch
        {
            LinkWire.Reason.HotspotActive => Words.T("Turn off Mobile Hotspot on this PC to use a fast link."),
            LinkWire.Reason.NoGoSupport => Words.T("This PC's Wi-Fi adapter could not start a Wi-Fi Direct group."),
            LinkWire.Reason.RadioOff => Words.T("Wi-Fi is off on this PC."),
            LinkWire.Reason.NoIp => Words.T("The Wi-Fi Direct adapter got no address."),
            LinkWire.Reason.JoinFailed => Words.T("The phone could not join the PC's Wi-Fi Direct network."),
            LinkWire.Reason.ApprovalDenied => Words.T("The connection request was declined on the phone."),
            LinkWire.Reason.Vpn => Words.T("A VPN is blocking the local connection."),
            LinkWire.Reason.ApiLevel => Words.T("The phone's Android version cannot join (Android 10 or later needed)."),
            LinkWire.Reason.Timeout => Words.T("The fast link did not come up in time."),
            LinkWire.Reason.Busy => Words.T("A fast link or transfer is already running."),
            LinkWire.Reason.User => Words.T("Cancelled."),
            _ => Words.T("Fast link failed ({0}).", reason),
        };

        private void Title_MouseLeftButtonUp(object sender, MouseButtonEventArgs e)
        {
            // Hidden Debug window for the Wi-Fi Direct device tests (S-W1/S-W3/S-W4): Ctrl+Shift+click the title.
            if ((Keyboard.Modifiers & (ModifierKeys.Control | ModifierKeys.Shift)) != (ModifierKeys.Control | ModifierKeys.Shift)) return;
            ClosePopup();
            ShowSingle(() => new LinkDebugWindow());
        }

        private Button IconButton(string glyph, string label)
        {
            var b = new Button { Style = St("AB.Button.Icon"), Content = glyph, ToolTip = label };
            AutomationProperties.SetName(b, label);
            return b;
        }

        private UIElement BuildTransferRow(TransferView t)
        {
            var row = new Border { Background = Res("AB.Fill"), CornerRadius = new CornerRadius(10), Padding = new Thickness(10, 8, 10, 10), Margin = new Thickness(0, 0, 0, 6) };
            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.Child = grid;

            var icon = new TextBlock
            {
                Style = St("AB.Glyph"), Text = t.Incoming ? "\uE896" : "\uE898", FontSize = 14, Margin = new Thickness(0, 0, 10, 0), VerticalAlignment = VerticalAlignment.Top,
                Foreground = t.State == TransferState.Failed ? Res("AB.Destructive") : Res("AB.Foreground"),
            };
            grid.Children.Add(icon);

            var body = new StackPanel();
            body.Children.Add(new TextBlock { Text = t.Label, Style = St("AB.Text"), TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis });
            body.Children.Add(new TextBlock { Text = (t.Incoming ? "from " : "to ") + t.PeerName + (t.State == TransferState.Failed && t.Error != null ? $" · {t.Error}" : ""), Style = St("AB.Text.Caption"), TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis });
            var bar = new ProgressBar { Style = St("AB.Progress"), Value = t.Fraction, Margin = new Thickness(0, 6, 0, 0) };
            if (t.State == TransferState.Failed) bar.Foreground = Res("AB.Destructive");
            body.Children.Add(bar);
            Grid.SetColumn(body, 1);
            grid.Children.Add(body);

            string right = t.State switch
            {
                TransferState.Done => Words.T("Done"),
                TransferState.Failed => Words.T("Failed"),
                _ => $"{(int)(t.Fraction * 100)}%",
            };
            var pct = new TextBlock { Text = right, Style = St("AB.Text.Caption"), Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Top, TextWrapping = TextWrapping.NoWrap };
            Grid.SetColumn(pct, 2);
            grid.Children.Add(pct);
            AutomationProperties.SetName(row, $"{(t.Incoming ? "Receiving" : "Sending")} {t.Label}, {right}");
            // Its card was swiped to the background: a click brings it back on screen.
            if (AirBridge.Drop.TransferHud.Backgrounded.Any(c => c.TransferKey == t.Key))
            {
                row.Cursor = System.Windows.Input.Cursors.Hand;
                row.ToolTip = Words.T("Show the card again");
                row.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (AirBridge.Drop.TransferHud.BringBackTransfer(t.Key)) ClosePopup(); };
            }
            return row;
        }

        private void ClosePopup() => RequestClose?.Invoke();

        private static void ShowSingle<T>(Func<T> create) where T : Window
        {
            Application.Current.Dispatcher.BeginInvoke(new Action(() =>
            {
                var existing = Application.Current.Windows.OfType<T>().FirstOrDefault();
                if (existing != null) { existing.Activate(); return; }
                create().Show();
            }));
        }

        private void OpenHostDiscovery_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            ShowSingle(() => new HostDiscoveryWindow());
        }

        private void OpenArrangement_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            ShowSingle(() => new DisplayArrangementWindow());
        }

        private void OpenFilters_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            ShowSingle(() => new ClipboardFiltersWindow());
        }

        private void Border_Drop(object sender, DragEventArgs e)
        {
            if (e.Data.GetDataPresent(DataFormats.FileDrop) && e.Data.GetData(DataFormats.FileDrop) is string[] files && files.Length > 0)
            {
                ClosePopup();
                App.ShowSendWindow(files);
            }
        }

        private void OpenGuide_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            GuideWindow.ShowNow();
        }

        private void OpenSetup_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            SetupWindow.ShowNow();
        }

        private void OpenNetworkCheck_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            ShowSingle(() => new NetworkCheckWindow());
        }

        private void AirWeb_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            AirBridge.AirWeb.AirWebHost.Show();
        }

        private void SendFiles_Click(object sender, RoutedEventArgs e) => PickFiles();

        private void PickFiles()
        {
            var dlg = new Microsoft.Win32.OpenFileDialog { Multiselect = true, Title = Words.T("Choose files to send") };
            ClosePopup();
            if (dlg.ShowDialog() == true && dlg.FileNames.Length > 0) App.ShowSendWindow(dlg.FileNames);
        }

        private void AddDevice_Click(object sender, RoutedEventArgs e)
        {
            _addTouched = true;
            _addOpen = !_addOpen;
            if (_addOpen) App.Peers?.Secrets.OnQrShown();
            Refresh();
        }

        private void OpenWindow_Click(object sender, RoutedEventArgs e)
        {
            ClosePopup();
            App.ShowMainWindow();
        }

        /// <summary>Settings is a page of its own in the same panel.</summary>
        private void SettingsToggle_Click(object sender, RoutedEventArgs e)
        {
            bool open = SettingsPanel.Visibility != Visibility.Visible;
            SettingsPanel.Visibility = open ? Visibility.Visible : Visibility.Collapsed;
            HomePage.Visibility = open ? Visibility.Collapsed : Visibility.Visible;
            Enter(open ? SettingsPanel : HomePage, open ? 14 : -14);
        }

        private void SettingsTab_Checked(object sender, RoutedEventArgs e)
        {
            if (SettingsComputers == null) return; // still being built
            SettingsGeneral.Visibility = TabGeneral.IsChecked == true ? Visibility.Visible : Visibility.Collapsed;
            SettingsPhone.Visibility = TabPhone.IsChecked == true ? Visibility.Visible : Visibility.Collapsed;
            SettingsComputers.Visibility = TabComputers.IsChecked == true ? Visibility.Visible : Visibility.Collapsed;
        }

        /// <summary>A page slides in a little and fades, unless Windows' animations are off.</summary>
        private static void Enter(FrameworkElement page, double from)
        {
            if (!SystemParameters.ClientAreaAnimation) return;
            var ease = new System.Windows.Media.Animation.CubicEase { EasingMode = System.Windows.Media.Animation.EasingMode.EaseOut };
            var move = new TranslateTransform();
            page.RenderTransform = move;
            move.BeginAnimation(TranslateTransform.XProperty, new System.Windows.Media.Animation.DoubleAnimation(from, 0, TimeSpan.FromMilliseconds(180)) { EasingFunction = ease });
            page.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(150)));
        }

        private static System.Collections.Generic.List<PeerInfo> MirrorablePhones() =>
            App.Peers?.Peers().Where(x => !PhoneMirrorHub.IsComputer(x) && PhoneMirrorHub.CanMirror(x)).ToList() ?? new();

        /// <summary>One phone: straight to its screen. Several: ask which.</summary>
        private void Mirror_Click(object sender, RoutedEventArgs e)
        {
            var phones = MirrorablePhones();
            if (phones.Count == 1) { ClosePopup(); PhoneMirrorWindows.Show(phones[0]); return; }
            var menu = new ContextMenu { PlacementTarget = MirrorTile, Placement = PlacementMode.Bottom };
            foreach (var p in phones) { var m = new MenuItem { Header = p.Name }; m.Click += (_, _) => { ClosePopup(); PhoneMirrorWindows.Show(p); }; menu.Items.Add(m); }
            menu.IsOpen = phones.Count > 0;
        }

        /// <summary>The name row was clicked: edit in place.</summary>
        private void RenameRow_Click(object sender, RoutedEventArgs e)
        {
            var peers = App.Peers;
            if (peers == null) return;
            NameBox.Text = peers.Identity.Name;
            RenameRow.Visibility = Visibility.Collapsed;
            RenameEdit.Visibility = Visibility.Visible;
            NameBox.Focus();
            NameBox.SelectAll();
        }

        private void NameBox_KeyDown(object sender, KeyEventArgs e)
        {
            if (e.Key == Key.Enter) { NameSave_Click(sender, e); e.Handled = true; }
            else if (e.Key == Key.Escape) { NameCancel_Click(sender, e); e.Handled = true; }
        }

        private void NameSave_Click(object sender, RoutedEventArgs e)
        {
            var peers = App.Peers;
            string name = NameBox.Text.Trim();
            if (peers != null && name.Length > 0 && name != peers.Identity.Name) peers.RenameSelf(name);
            NameCancel_Click(sender, e);
        }

        private void NameCancel_Click(object sender, RoutedEventArgs e)
        {
            RenameEdit.Visibility = Visibility.Collapsed;
            RenameRow.Visibility = Visibility.Visible;
            Keyboard.ClearFocus();
            Refresh();
        }

        private void StopAirWeb_Click(object sender, RoutedEventArgs e) => AirBridge.AirWeb.AirWebHost.Stop();

        private void ToggleGlass_Click(object sender, RoutedEventArgs e) => UiSettings.Glass = GlassSwitch.IsChecked == true;
        private void ToggleCaptureKeys_Click(object sender, RoutedEventArgs e) => UiSettings.CaptureKeyboard = CaptureKeysSwitch.IsChecked == true;
        private void ToggleHomeKeys_Click(object sender, RoutedEventArgs e) => UiSettings.ShortcutsLikeThisPc = HomeKeysSwitch.IsChecked == true;
        private void ToggleUnlockOnCross_Click(object sender, RoutedEventArgs e) => UiSettings.UnlockOnCross = UnlockOnCrossSwitch.IsChecked == true;
        private void ToggleForgetInactive_Click(object sender, RoutedEventArgs e) => UiSettings.ForgetInactiveAfter30Days = ForgetInactiveSwitch.IsChecked == true;

        private void ToggleStartup_Click(object sender, RoutedEventArgs e)
        {
            Startup.Enabled = StartupSwitch.IsChecked == true;
            Refresh();
        }

        private void ToggleDropShelf_Click(object sender, RoutedEventArgs e)
        {
            AirBridge.Drop.DropSettings.ShelfEnabled = !AirBridge.Drop.DropSettings.ShelfEnabled;
            Refresh();
        }

        private void TogglePreview_Click(object sender, RoutedEventArgs e)
        {
            UiSettings.SpacePreview = !UiSettings.SpacePreview;
            Refresh();
        }

        private void ToggleCardAutoHide_Click(object sender, RoutedEventArgs e)
        {
            AirBridge.Drop.DropSettings.AutoHideFinished = !AirBridge.Drop.DropSettings.AutoHideFinished;
            Refresh();
        }

        private void OpenScreenTime_Click(object sender, RoutedEventArgs e) { RequestClose?.Invoke(); ScreenTimeWindow.ShowWindow(); }

        private void OpenPhoneNotifs_Click(object sender, RoutedEventArgs e) { RequestClose?.Invoke(); Phone.PhoneNotifsWindow.ShowWindow(); }

        private void TogglePhoneNotifs_Click(object sender, RoutedEventArgs e)
        {
            Phone.PhoneSettings.ShowNotifs = !Phone.PhoneSettings.ShowNotifs;
            Refresh();
        }

        private void ToggleIPhone_Click(object sender, RoutedEventArgs e) => Phone.PhoneSettings.IPhoneAlerts = IPhoneSwitch.IsChecked == true;

        private void ToggleTalkHere_Click(object sender, RoutedEventArgs e)
        {
            Phone.PhoneSettings.TalkHere = TalkSwitch.IsChecked == true;
        }

        private void TogglePhoneCalls_Click(object sender, RoutedEventArgs e)
        {
            Phone.PhoneSettings.ShowCalls = !Phone.PhoneSettings.ShowCalls;
            Refresh();
        }

        /// <summary>Smart (rings where you are) → Always → Never.</summary>
        private void RingMode_Click(object sender, RoutedEventArgs e)
        {
            Phone.PhoneSettings.RingMode = Phone.PhoneSettings.RingMode switch
            {
                Phone.RingMode.Smart => Phone.RingMode.Always,
                Phone.RingMode.Always => Phone.RingMode.Never,
                _ => Phone.RingMode.Smart,
            };
            Refresh();
        }

        private void Quit_Click(object sender, RoutedEventArgs e) => Application.Current.Shutdown();
    }
}
