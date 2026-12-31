using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using AirBridge.Input;

namespace AirBridge
{
    /// <summary>
    /// Shows the real monitor layout (physical pixels, scaled), lets the user drop each controllable peer onto one
    /// outer edge of the desktop's bounding box, and makes the mapping explicit: per edge "→ peer", which peer is
    /// being controlled / controlling this PC (§8.6), and the push-through capture settings (§8.2).
    /// Placements are persisted by peer id through <see cref="Layout"/>.
    /// </summary>
    public partial class DisplayArrangementWindow : Window
    {
        private const double Pad = 62;          // room around the desktop for peer tiles
        private const double Thickness = 48;    // tile depth perpendicular to its edge
        private const double Gap = 6;

        private static readonly Edge?[] EdgeChoices = { null, Edge.Left, Edge.Right, Edge.Top, Edge.Bottom };
        private static readonly Edge[] AllEdges = { Edge.Left, Edge.Right, Edge.Top, Edge.Bottom };
        private static readonly (Input.Arrange.EdgeAlign Align, string Label)[] AlignChoices =
        {
            (Input.Arrange.EdgeAlign.Start, "Start"),
            (Input.Arrange.EdgeAlign.Middle, "Middle"),
            (Input.Arrange.EdgeAlign.End, "End"),
        };

        private double _boxL, _boxT, _boxW, _boxH;
        private bool _building;

        private string? _dragId;
        private Border? _dragTile;
        private Edge _dragEdge;
        private double _dragOffset, _dragSize;

        private sealed record Row(string Id, string Name, bool Online, PeerPlacement? Placement);

        public DisplayArrangementWindow()
        {
            InitializeComponent();
            UiKit.Dark(this);
            UiKit.Standard(this, 900, 600);
            Loaded += OnLoaded;
            Closed += OnClosed;
        }

        private Brush Res(string key) => (Brush)FindResource(key);

        private void OnLoaded(object sender, RoutedEventArgs e)
        {
            PeerDirectory.Changed += OnExternalChange;
            Layout.Changed += OnExternalChange;
            ControlState.Changed += OnExternalChange;
            Refresh();
        }

        private void OnClosed(object? sender, EventArgs e)
        {
            PeerDirectory.Changed -= OnExternalChange;
            Layout.Changed -= OnExternalChange;
            ControlState.Changed -= OnExternalChange;
        }

        private void OnExternalChange() => Dispatcher.BeginInvoke(new Action(() => { if (_dragId == null && IsLoaded) Refresh(); }));

        // ------------------------------------------------------------------ settings

        private void SwapCmdCtrl_Changed(object sender, RoutedEventArgs e)
        {
            if (_building) return;
            Layout.SetSwapCmdCtrlForMac(SwapCmdCtrl.IsChecked == true);
        }

        private void RequireAlt_Changed(object sender, RoutedEventArgs e)
        {
            if (_building) return;
            Layout.SetCaptureRequireAlt(RequireAlt.IsChecked == true);
        }

        private void Strength_Checked(object sender, RoutedEventArgs e)
        {
            if (_building || sender is not RadioButton { Tag: string strength }) return;
            Layout.SetCaptureStrength(strength);
        }

        // ------------------------------------------------------------------ edge glow colour

        private static readonly string[] GlowChoices =
            { "#5B9DFF", "#F4F4F6", "#FF7A7A", "#FFC53D", "#34D399", "#22D3EE", "#A78BFA", "#F472B6", "#FB923C" };

        private void BuildGlowSwatches(string current)
        {
            EdgeSwatches.Children.Clear();
            foreach (var hex in GlowChoices)
            {
                var c = (Color)ColorConverter.ConvertFromString(hex);
                bool on = string.Equals(hex, current, StringComparison.OrdinalIgnoreCase);
                var swatch = new Border
                {
                    Width = 24, Height = 24, CornerRadius = new CornerRadius(12), Margin = new Thickness(0, 0, 8, 8), Cursor = Cursors.Hand,
                    Background = new SolidColorBrush(c), BorderThickness = new Thickness(2),
                    BorderBrush = on ? Brushes.White : Brushes.Transparent, Tag = hex, Focusable = true,
                };
                AutomationProperties.SetName(swatch, Words.T("Edge glow {0}", hex) + (on ? ", selected" : ""));
                swatch.MouseLeftButtonUp += (_, _) => Layout.SetEdgeColor(hex);
                swatch.KeyDown += (_, e) => { if (e.Key is Key.Enter or Key.Space) { Layout.SetEdgeColor(hex); e.Handled = true; } };
                EdgeSwatches.Children.Add(swatch);
            }
        }

        private void EdgeHex_Commit(object sender, RoutedEventArgs e)
        {
            if (_building) return;
            string t = EdgeHex.Text.Trim();
            if (!t.StartsWith('#')) t = "#" + t;
            Layout.SetEdgeColor(t);
            EdgeHex.Text = Layout.EdgeColorHex(); // a typo snaps back to the colour in use
        }

        private void EdgeHex_KeyDown(object sender, KeyEventArgs e)
        {
            if (e.Key == Key.Enter) { EdgeHex_Commit(sender, e); e.Handled = true; }
        }

        private void EdgeReset_Click(object sender, RoutedEventArgs e) => Layout.SetEdgeColor(LayoutData.DefaultEdgeColor);

        private void LoadSettings(LayoutData s)
        {
            BuildGlowSwatches(s.EdgeColor);
            EdgeHex.Text = s.EdgeColor;
            EdgeReset.Visibility = string.Equals(s.EdgeColor, LayoutData.DefaultEdgeColor, StringComparison.OrdinalIgnoreCase) ? Visibility.Collapsed : Visibility.Visible;
            SwapCmdCtrl.IsChecked = s.SwapCmdCtrlForMac;
            RequireAlt.IsChecked = s.CaptureRequireAlt;
            StrengthEasy.IsChecked = s.CaptureStrength == "easy";
            StrengthNormal.IsChecked = s.CaptureStrength == "normal";
            StrengthFirm.IsChecked = s.CaptureStrength == "firm";
            double px = LayoutData.ThresholdFor(s.CaptureStrength);
            StrengthHint.Text = Words.T("Keep pushing about {0} px past the edge within half a second to cross.", $"{px:0}") +
                (s.CaptureRequireAlt ? (" " + Words.T("Hold Alt while pushing.")) : "");
        }

        // ------------------------------------------------------------------ data

        private List<Row> Rows()
        {
            var online = PeerDirectory.Current;
            if (online.Count == 0) online = PeerBus.Peers();
            var placements = Layout.Snapshot();
            var rows = new List<Row>();
            foreach (var p in online.Where(p => p.Caps.Contains("ctl_target")))
                rows.Add(new Row(p.Id, p.Name, true, placements.GetValueOrDefault(p.Id)));
            foreach (var (id, pl) in placements)
                if (pl.Edge != null && rows.All(r => r.Id != id) && App.Peers?.Store.Get(id) != null)
                    rows.Add(new Row(id, string.IsNullOrEmpty(pl.Name) ? id[..Math.Min(8, id.Length)] : pl.Name, false, pl));
            return rows;
        }

        // ------------------------------------------------------------------ build

        private void Refresh()
        {
            string? focusKey = (Keyboard.FocusedElement as DependencyObject) is { } f ? AutomationProperties.GetAutomationId(f) : null;
            _building = true;
            try
            {
                var settings = Layout.Settings();
                LoadSettings(settings);
                RefreshLease();

                LayoutCanvas.Children.Clear();

                var mons = Monitors.Enumerate();
                var u = Monitors.Union(mons);
                double cw = LayoutCanvas.Width, ch = LayoutCanvas.Height;
                double scale = Math.Min((cw - 2 * Pad) / Math.Max(1, u.Width), (ch - 2 * Pad) / Math.Max(1, u.Height));
                _boxW = u.Width * scale; _boxH = u.Height * scale;
                _boxL = (cw - _boxW) / 2; _boxT = (ch - _boxH) / 2;

                var outline = new Rectangle
                {
                    Width = _boxW + 2, Height = _boxH + 2,
                    Stroke = Res("BorderBrush"),
                    StrokeDashArray = new DoubleCollection { 3, 3 }, StrokeThickness = 1,
                };
                Canvas.SetLeft(outline, _boxL - 1); Canvas.SetTop(outline, _boxT - 1);
                LayoutCanvas.Children.Add(outline);

                int n = 1;
                foreach (var m in mons)
                {
                    var b = m.Bounds;
                    var mon = new Border
                    {
                        Width = Math.Max(4, b.Width * scale - 2), Height = Math.Max(4, b.Height * scale - 2),
                        Background = Res(m.Primary ? "Secondary" : Words.T("Muted")),
                        BorderBrush = Res("BorderBrush"), BorderThickness = new Thickness(1),
                        CornerRadius = new CornerRadius(6),
                        Child = new TextBlock
                        {
                            Text = $"{n}{(m.Primary ? " · " + Words.T("Primary") : "")}\n{b.Width}×{b.Height}",
                            Foreground = Res("Foreground"), FontSize = 12, TextAlignment = TextAlignment.Center,
                            HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
                        },
                        ToolTip = $"{m.Device}  {b.Width}×{b.Height} at ({b.Left},{b.Top}), {m.Scale * 100:0}%",
                    };
                    Canvas.SetLeft(mon, _boxL + (b.Left - u.Left) * scale + 1);
                    Canvas.SetTop(mon, _boxT + (b.Top - u.Top) * scale + 1);
                    LayoutCanvas.Children.Add(mon);
                    n++;
                }

                var rows = Rows();
                foreach (var r in rows)
                {
                    if (r.Placement is { } pl && EdgeExt.Parse(pl.Edge) is Edge e)
                        LayoutCanvas.Children.Add(MakeTile(r, e, pl.Offset, pl.Size, settings.EdgeCaptureEnabled(e)));
                }
                ShowRows(rows);
                if (rows.Count == 0)
                {
                    PeerRows.Children.Add(new TextBlock
                    {
                        Text = Words.T("No controllable devices connected yet. Connect a phone or Mac to arrange it here."),
                        Style = (Style)FindResource("Hint"),
                    });
                }
                foreach (var edge in AllEdges) ShowEdge(edge, rows, settings);
            }
            finally { _building = false; }
            if (focusKey is { Length: > 0 }) RestoreFocus(this, focusKey);
        }

        private static bool RestoreFocus(DependencyObject root, string key)
        {
            foreach (var child in LogicalTreeHelper.GetChildren(root).OfType<DependencyObject>())
            {
                if (child is UIElement el && AutomationProperties.GetAutomationId(child) == key && el.Focusable)
                {
                    Keyboard.Focus(el);
                    return true;
                }
                if (RestoreFocus(child, key)) return true;
            }
            return false;
        }

        private void RefreshLease()
        {
            string? controlling = ControlState.ControllingId, controlledBy = ControlState.ControlledById;
            if (controlling != null)
            {
                LeaseDot.Fill = Res("Accent");
                LeaseText.Text = Words.T("Controlling {0} · Esc 3× to return", ControlState.NameOf(controlling));
            }
            else if (controlledBy != null)
            {
                LeaseDot.Fill = Res("Accent");
                LeaseText.Text = Words.T("Controlled by {0}", ControlState.NameOf(controlledBy)) +
                    (ControlState.ControlledExplicit ? (" " + Words.T("· its cursor is on this PC")) : (" " + Words.T("· trackpad or touch input")));
            }
            else
            {
                LeaseDot.Fill = Res("MutedForeground");
                LeaseText.Text = Words.T("Not controlling or being controlled");
            }
        }

        // Rows stay and only their words change: a row made anew would play its switch's animation again on every change.
        private readonly Dictionary<Edge, (TextBlock Line, TextBlock Sub, CheckBox Toggle)> _edgeRows = new();

        private void ShowEdge(Edge edge, List<Row> rows, LayoutData settings)
        {
            var here = rows.Where(r => EdgeExt.Parse(r.Placement?.Edge) == edge).OrderBy(r => r.Placement!.Offset).ToList();
            var assigned = here.FirstOrDefault(r => ControlState.ControllingId == r.Id) ?? here.FirstOrDefault(r => r.Online) ?? here.FirstOrDefault();
            bool enabled = settings.EdgeCaptureEnabled(edge);
            if (!_edgeRows.TryGetValue(edge, out var row))
            {
                var grid = new Grid { Margin = new Thickness(0, 4, 0, 4) };
                grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                row = (new TextBlock { FontSize = 13, Foreground = Res("Foreground"), TextTrimming = TextTrimming.CharacterEllipsis },
                       new TextBlock { FontSize = 11, Margin = new Thickness(0, 2, 0, 0) },
                       new CheckBox { Style = (Style)FindResource("Switch"), IsChecked = enabled, Tag = edge, VerticalAlignment = VerticalAlignment.Center });
                grid.Children.Add(new StackPanel { Children = { row.Line, row.Sub } });
                AutomationProperties.SetName(row.Toggle, Words.T("Allow crossing through the {0} edge", Words.T(edge.ToString())));
                AutomationProperties.SetAutomationId(row.Toggle, $"edge:{edge}");
                row.Toggle.Checked += EdgeToggle_Changed;
                row.Toggle.Unchecked += EdgeToggle_Changed;
                Grid.SetColumn(row.Toggle, 1);
                grid.Children.Add(row.Toggle);
                EdgeRows.Children.Add(grid);
                _edgeRows[edge] = row;
            }
            row.Line.Inlines.Clear();
            row.Line.Inlines.Add(new System.Windows.Documents.Run($"{edge} edge "));
            row.Line.Inlines.Add(new System.Windows.Documents.Run("→ ") { Foreground = Res("MutedForeground") });
            row.Line.Inlines.Add(new System.Windows.Documents.Run(here.Count == 0 ? Words.T("nothing") : string.Join(", ", here.Select(r => here.Count == 1 ? r.Name : $"{r.Name} {r.Placement!.Size * 100:0}%")))
            {
                Foreground = assigned == null ? Res("MutedForeground") : Res("Foreground"),
                FontWeight = assigned == null ? FontWeights.Normal : FontWeights.SemiBold,
            });
            row.Sub.Text = assigned == null ? Words.T("No device on this edge")
                : ControlState.ControllingId == assigned.Id ? Words.T("Controlling now")
                : !assigned.Online ? Words.T("Offline · this edge does nothing")
                : !enabled ? Words.T("Crossing turned off")
                : here.Count > 1 ? Words.T("Shared · push through at the part that leads there") : Words.T("Online · push through to control");
            row.Sub.Foreground = assigned != null && ControlState.ControllingId == assigned.Id ? Res("Accent") : Res("MutedForeground");
            if (row.Toggle.IsChecked != enabled) row.Toggle.IsChecked = enabled;
            row.Toggle.ToolTip = Words.T("Crossing through the {0} edge is {1}", Words.T(edge.ToString().ToLowerInvariant()), Words.T(enabled ? "on" : "off"));
        }

        private readonly Dictionary<string, (string What, UIElement Row)> _peerRows = new();

        /// <summary>The device list: a row is made again only when that device changed.</summary>
        private void ShowRows(List<Row> rows)
        {
            var now = new List<UIElement>();
            foreach (var r in rows)
            {
                string what = $"{r.Name}|{r.Online}|{r.Placement?.Edge}|{Math.Round((r.Placement?.Offset ?? 0) * 100)}|{Math.Round((r.Placement?.Size ?? 0) * 100)}";
                if (!_peerRows.TryGetValue(r.Id, out var have) || have.What != what) _peerRows[r.Id] = have = (what, MakeRow(r));
                now.Add(have.Row);
            }
            if (now.Count == PeerRows.Children.Count && now.Select((x, i) => ReferenceEquals(x, PeerRows.Children[i])).All(x => x)) return;
            PeerRows.Children.Clear();
            foreach (var x in now) PeerRows.Children.Add(x);
        }

        private void EdgeToggle_Changed(object sender, RoutedEventArgs e)
        {
            if (_building || sender is not CheckBox { Tag: Edge edge } cb) return;
            Layout.SetEdgeCaptureEnabled(edge, cb.IsChecked == true);
        }

        private Border MakeTile(Row r, Edge e, double offset, double size, bool edgeEnabled)
        {
            bool active = ControlState.ControllingId == r.Id;
            bool lit = r.Online && edgeEnabled;
            var tile = new Border
            {
                Background = Res(lit ? "Accent" : "Secondary"),
                BorderBrush = active ? Brushes.White : Res(lit ? "Accent" : "BorderBrush"),
                BorderThickness = new Thickness(active ? 2 : 1),
                CornerRadius = new CornerRadius(8),
                Cursor = Cursors.SizeAll,
                Tag = r,
                ToolTip = !r.Online ? Words.T("{0} (offline)", r.Name) : !edgeEnabled ? Words.T("{0} (crossing off)", r.Name) : active ? Words.T("{0} (controlling now)", r.Name) : r.Name,
                Child = new TextBlock
                {
                    Text = r.Name, Foreground = Res(lit ? "OnAccent" : "Foreground"), FontSize = 11, FontWeight = FontWeights.SemiBold,
                    TextWrapping = TextWrapping.WrapWithOverflow, TextTrimming = TextTrimming.CharacterEllipsis, TextAlignment = TextAlignment.Center, // breaks between words only
                    HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(3),
                },
            };
            PlaceTile(tile, e, offset, size);
            tile.MouseLeftButtonDown += Tile_MouseDown;
            tile.MouseMove += Tile_MouseMove;
            tile.MouseLeftButtonUp += Tile_MouseUp;
            tile.MouseWheel += Tile_MouseWheel;
            return tile;
        }

        private void PlaceTile(Border tile, Edge e, double offset, double size)
        {
            double len = e.IsVertical() ? _boxH : _boxW;
            double along = (e.IsVertical() ? _boxT : _boxL) + offset * len;
            double span = Math.Max(16, size * len);
            // The name on one line, along the tile: upright tiles on the left and right read sideways instead of breaking up.
            if (tile.Child is TextBlock name) name.LayoutTransform = e.IsVertical() ? new RotateTransform(e == Edge.Left ? -90 : 90) : Transform.Identity;
            switch (e)
            {
                case Edge.Left: tile.Width = Thickness; tile.Height = span; Canvas.SetLeft(tile, _boxL - Thickness - Gap); Canvas.SetTop(tile, along); break;
                case Edge.Right: tile.Width = Thickness; tile.Height = span; Canvas.SetLeft(tile, _boxL + _boxW + Gap); Canvas.SetTop(tile, along); break;
                case Edge.Top: tile.Width = span; tile.Height = Thickness; Canvas.SetLeft(tile, along); Canvas.SetTop(tile, _boxT - Thickness - Gap); break;
                default: tile.Width = span; tile.Height = Thickness; Canvas.SetLeft(tile, along); Canvas.SetTop(tile, _boxT + _boxH + Gap); break;
            }
        }

        private UIElement MakeRow(Row r)
        {
            var outer = new StackPanel { Margin = new Thickness(0, 4, 0, 4) };
            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var name = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            name.Children.Add(new Ellipse
            {
                Width = 8, Height = 8, VerticalAlignment = VerticalAlignment.Center,
                Fill = Res(r.Online ? "Accent" : "BorderBrush"),
                ToolTip = r.Online ? Words.T("Online") : Words.T("Offline"),
            });
            name.Children.Add(new TextBlock
            {
                Text = r.Online ? r.Name : Words.T("{0}  (offline)", r.Name),
                Foreground = Res(r.Online ? "Foreground" : "MutedForeground"),
                FontSize = 13, Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
            grid.Children.Add(name);

            var seg = new StackPanel { Orientation = Orientation.Horizontal };
            var current = EdgeExt.Parse(r.Placement?.Edge);
            foreach (var c in EdgeChoices)
            {
                var rb = new RadioButton
                {
                    Style = (Style)FindResource("Segment"),
                    GroupName = "edge:" + r.Id,
                    Content = c == null ? Words.T("Off") : Words.T(c.ToString()!),
                    IsChecked = c == current,
                    Tag = (r, c),
                };
                AutomationProperties.SetName(rb, c == null ? Words.T("{0}: not arranged", r.Name) : Words.T("{0}: {1} edge", r.Name, Words.T(c.ToString()!)));
                AutomationProperties.SetAutomationId(rb, $"peer:{r.Id}:{c?.ToWire() ?? "off"}");
                rb.Checked += EdgeChoice_Checked;
                seg.Children.Add(rb);
            }
            Grid.SetColumn(seg, 1);
            grid.Children.Add(seg);
            outer.Children.Add(grid);

            if (current != null)
            {
                var controls = new StackPanel
                {
                    Orientation = Orientation.Horizontal,
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Margin = new Thickness(0, 6, 0, 2),
                };
                // How much of the edge leads there.
                int pct = (int)Math.Round(r.Placement!.Size * 100);
                Button Step(string glyph, string label, int to)
                {
                    var b = new Button { Style = (Style)Application.Current.FindResource("AB.Button.Icon"), Content = glyph, Width = 26, Height = 26, MinWidth = 26, MinHeight = 26, FontSize = 10, IsEnabled = to is >= 10 and <= 100, ToolTip = label };
                    AutomationProperties.SetName(b, $"{r.Name}: {label}");
                    AutomationProperties.SetAutomationId(b, $"size:{r.Id}:{label}");
                    b.Click += (_, _) => Layout.Resize(r.Id, r.Name, to / 100.0);
                    return b;
                }
                controls.Children.Add(Step("\uE738", Words.T("Less of the edge"), Math.Max(10, (pct - 1) / 5 * 5)));
                controls.Children.Add(new TextBlock { Text = pct + "%", Width = 38, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Center, FontSize = 12, Foreground = Res("Foreground"), ToolTip = Words.T("How much of the edge leads there") });
                controls.Children.Add(Step("\uE710", Words.T("More of the edge"), Math.Min(100, pct / 5 * 5 + 5)));
                controls.Children.Add(new Border { Width = 12 });

                // Corner / middle alignment presets along the edge.
                var activeAlign = Input.Arrange.ActiveAlign(r.Placement!);
                foreach (var (align, rawLabel) in AlignChoices)
                {
                    string label = Words.T(rawLabel);
                    bool on = activeAlign == align;
                    var b = new Button
                    {
                        Style = (Style)Application.Current.FindResource("AB.Button"),
                        Content = label,
                        Height = 26,
                        MinHeight = 26,
                        Padding = new Thickness(10, 0, 10, 0),
                        Margin = new Thickness(0, 0, 4, 0),
                        FontSize = 11.5,
                        FontWeight = on ? FontWeights.SemiBold : FontWeights.Normal,
                        Background = Res(on ? "Accent" : "Muted"),
                        Foreground = Res(on ? "OnAccent" : "MutedForeground"),
                    };
                    AutomationProperties.SetName(b, $"{r.Name}: {label}");
                    AutomationProperties.SetAutomationId(b, $"align:{r.Id}:{align}");
                    var chosen = align;
                    b.Click += (_, _) => Layout.Align(r.Id, r.Name, chosen);
                    controls.Children.Add(b);
                }
                outer.Children.Add(controls);
            }
            return outer;
        }

        private void EdgeChoice_Checked(object sender, RoutedEventArgs e)
        {
            if (_building || sender is not RadioButton { Tag: ValueTuple<Row, Edge?> tag }) return;
            var (r, edge) = tag;
            var at = Layout.Snapshot().GetValueOrDefault(r.Id);
            double size = at?.Edge != null ? at.Size : 0.5;
            double offset = at?.Edge != null ? at.Offset : 0.25;
            Layout.Place(r.Id, r.Name, edge, offset, size);
        }

        // ------------------------------------------------------------------ drag to assign

        private int _dragEnd; // -1 = the near end (top, left), 1 = the far end, 0 = the whole tile

        private static int EndAt(Border tile, Edge edge, Point p)
        {
            double at = edge.IsVertical() ? p.Y : p.X, len = edge.IsVertical() ? tile.Height : tile.Width, grip = Math.Min(11, len / 4);
            return at < grip ? -1 : at > len - grip ? 1 : 0;
        }

        private void Tile_MouseDown(object sender, MouseButtonEventArgs e)
        {
            if (sender is not Border { Tag: Row r } tile || r.Placement is null) return;
            _dragId = r.Id;
            _dragTile = tile;
            _dragEdge = EdgeExt.Parse(r.Placement.Edge) ?? Edge.Right;
            _dragOffset = r.Placement.Offset;
            _dragSize = r.Placement.Size;
            _dragEnd = EndAt(tile, _dragEdge, e.GetPosition(tile));
            tile.CaptureMouse();
            e.Handled = true; // don't start a window drag
        }

        private void Tile_MouseMove(object sender, MouseEventArgs e)
        {
            if (_dragId == null || _dragTile == null)
            {
                if (sender is Border { Tag: Row { Placement: { } at } } t && EdgeExt.Parse(at.Edge) is Edge side)
                    t.Cursor = EndAt(t, side, e.GetPosition(t)) == 0 ? Cursors.SizeAll : side.IsVertical() ? Cursors.SizeNS : Cursors.SizeWE;
                return;
            }
            var p = e.GetPosition(LayoutCanvas);
            if (_dragEnd != 0)
            {
                // Pulling an end: how much of the edge leads there.
                double to = _dragEdge.IsVertical() ? (p.Y - _boxT) / _boxH : (p.X - _boxL) / _boxW, end = _dragOffset + _dragSize;
                if (_dragEnd < 0) { _dragOffset = Math.Clamp(to, 0, end - 0.1); _dragSize = end - _dragOffset; }
                else _dragSize = Math.Clamp(to, _dragOffset + 0.1, 1) - _dragOffset;
                PlaceTile(_dragTile, _dragEdge, _dragOffset, _dragSize);
                return;
            }
            // The side the pointer is most "outside" of (or nearest to, when inside the desktop box).
            var candidates = new (Edge edge, double outside)[]
            {
                (Edge.Left, _boxL - p.X),
                (Edge.Right, p.X - (_boxL + _boxW)),
                (Edge.Top, _boxT - p.Y),
                (Edge.Bottom, p.Y - (_boxT + _boxH)),
            };
            _dragEdge = candidates.OrderByDescending(c => c.outside).First().edge;
            double frac = _dragEdge.IsVertical() ? (p.Y - _boxT) / _boxH : (p.X - _boxL) / _boxW;
            _dragOffset = Math.Clamp(frac - _dragSize / 2, 0, 1 - _dragSize);
            PlaceTile(_dragTile, _dragEdge, _dragOffset, _dragSize);
        }

        private void Tile_MouseUp(object sender, MouseButtonEventArgs e)
        {
            if (_dragId == null || _dragTile == null) return;
            _dragTile.ReleaseMouseCapture();
            var r = (Row)_dragTile.Tag;
            string id = _dragId;
            _dragId = null;
            _dragTile = null;
            Layout.Place(id, r.Name, _dragEdge, _dragOffset, _dragSize);
            e.Handled = true;
        }

        private void Tile_MouseWheel(object sender, MouseWheelEventArgs e)
        {
            if (_dragId != null || sender is not Border { Tag: Row r } || r.Placement is not { } pl || EdgeExt.Parse(pl.Edge) == null) return;
            Layout.Resize(r.Id, r.Name, pl.Size + 0.05 * e.Delta / 120.0);
            e.Handled = true;
        }
    }
}
