using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace AirBridge
{
    /// <summary>What AirBridge can do and which keys do it, by what you want to do. The same topics as on the Mac (TipsWindow).</summary>
    public sealed class GuideWindow : Window
    {
        /// <param name="Keys">"Ctrl C|Ctrl V" = either; spaces join keys pressed together. Null = no keys.</param>
        private sealed record Tip(string What, string? Keys, string? More = null, string? Mac = null, string? MacMore = null);
        private sealed record Topic(string Glyph, string Title, string Intro, Tip[] Tips);

        private static Topic[] Topics => new Topic[]
        {
            new("", Words.T("One mouse, all devices"), Words.T("Push the pointer firmly through the side of the screen where the other device sits. It carries on there, and from there on to the next one."), new[]
            {
                new Tip(Words.T("Come back"), null, Words.T("Push back through the side you came in by.")),
                new Tip(Words.T("Come back from anywhere"), "Esc Esc Esc", Words.T("Quickly, one after the other.")),
                new Tip(Words.T("Any keyboard works"), null, Words.T("Went from another computer through this one to the phone? Both keyboards type on the phone. Move this computer's own mouse and its keyboard is back here.")),
                new Tip(Words.T("Choose the sides"), null, Words.T("AirBridge › Displays. Two devices can share a side; pull the end of a tile to divide it.")),
                new Tip(Words.T("Hold on to things"), null, Words.T("With the mouse button held the pointer stays, so a selection can go right up to the edge.")),
            }),
            new("", Words.T("Your phone from this keyboard"), Words.T("With the pointer on the phone, the keyboard is the phone's too. Tap a text field and just type."), new[]
            {
                new Tip(Words.T("Home"), "Win", Words.T("Tap it on its own."), "⌘", Words.T("Tap the left one on its own.")),
                new Tip(Words.T("Back"), "Esc|Alt ←", null, "esc"),
                new Tip(Words.T("Open apps"), "Win Tab", null, "⌫", Words.T("While you aren't typing. F3 works too.")),
                new Tip(Words.T("The app before this one"), "Alt Tab", null, "⌘ tab"),
                new Tip(Words.T("All apps"), "Win S", null, "⌘ space"),
                new Tip(Words.T("Notifications"), "Win N", Words.T("Again for quick settings, again to close."), "right⌘", Words.T("Again for quick settings, again to close.")),
                new Tip(Words.T("Volume"), "Vol−/Vol+", Words.T("This keyboard's own keys."), "F11/F12", Words.T("The keys in the top row.")),
                new Tip(Words.T("Brightness"), "Win F5/Win F6", null, "F1/F2"),
                new Tip(Words.T("Music: back, play, next"), "Win F7/Win F8/Win F9", Words.T("Or this keyboard's own keys, if it has them."), "F7/F8/F9", Words.T("The keys in the top row.")),
                new Tip(Words.T("Do Not Disturb"), "Win F10", null, "F6"),
                new Tip(Words.T("Scroll, swipe pages"), null, Words.T("Two fingers on the trackpad, or the wheel. Flick, and the phone glides on.")),
                new Tip(Words.T("Long press"), "H", Words.T("While you aren't typing. Or the right mouse button."), "H"),
                new Tip(Words.T("Drag"), "D", Words.T("While you aren't typing. Or hold the left mouse button."), "D"),
                new Tip(Words.T("Delete a word"), "Ctrl ⌫", null, "⌥ ⌫"),
                new Tip(Words.T("Delete the line"), "Shift Home ⌫", null, "⌘ ⌫"),
            }),
            new("", Words.T("Copy here, paste there"), Words.T("What you copy on one device is ready to paste on the others. It stays between your devices."), new[]
            {
                new Tip(Words.T("Text, pictures, files"), "Ctrl C|Ctrl V", Words.T("Up to 25 MB for a picture, 100 MB for files.")),
                new Tip(Words.T("A part of the screen"), "Win Shift S", Words.T("Snip it here, paste it on the phone.")),
                new Tip(Words.T("From an Android phone by itself"), null, Words.T("Switch on Typing & Clipboard in AirBridge on the phone.")),
                new Tip(Words.T("From an iPhone"), null, Words.T("Open AirBridge on it, or use its keyboard or Back Tap.")),
                new Tip(Words.T("Keep something back"), null, Words.T("AirBridge › Clipboard: text that fits a filter is never sent.")),
            }),
            new("", Words.T("Send files"), Words.T("Straight over your own Wi-Fi, at full speed, no size limit."), new[]
            {
                new Tip(Words.T("Drag them over"), null, Words.T("Drag files through the side of the screen and let go on the other device.")),
                new Tip(Words.T("Drop shelf"), null, Words.T("Drag files to the small target above the tray.")),
                new Tip(Words.T("From Explorer"), null, Words.T("Right-click › Show more options › Send via AirBridge.")),
                new Tip(Words.T("To a device without AirBridge"), null, Words.T("AirBridge › AirWeb shows a code. Any phone or computer opens it in its browser.")),
            }),
            new("", Words.T("See a screen, take a call"), Words.T("Other devices in a window on this PC."), new[]
            {
                new Tip(Words.T("The phone's screen"), null, Words.T("AirBridge › Mirror phone. Click, type and scroll in it.")),
                new Tip(Words.T("Another computer's screen"), null, Words.T("AirBridge › the … next to it › Show its screen.")),
                new Tip(Words.T("Notifications"), null, Words.T("Answer, reply or clear them here; they go from the phone too.")),
                new Tip(Words.T("Calls"), null, Words.T("They ring here. Answer, decline or mute from the call window.")),
            }),
            new("", Words.T("Look inside a file"), Words.T("A quick look without opening an app."), new[]
            {
                new Tip(Words.T("Preview"), Words.T("Space"), Words.T("Select a file in Explorer or on the desktop: pictures, video, music, PDF, text and more.")),
                new Tip(Words.T("The next file"), "↑|↓", Words.T("The preview follows.")),
                new Tip(Words.T("Close it"), "Space|Esc"),
            }),
        };

        private static GuideWindow? _open;
        private readonly StackPanel _list = new();
        private readonly ScrollViewer _page = new() { VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Focusable = false };

        private static T Res<T>(string key) where T : class => (T)Application.Current.FindResource(key);

        public static void ShowNow()
        {
            if (_open == null) { _open = new GuideWindow(); _open.Closed += (_, _) => _open = null; _open.Show(); }
            if (_open.WindowState == WindowState.Minimized) _open.WindowState = WindowState.Normal;
            _open.Activate();
        }

        private GuideWindow()
        {
            Title = Words.T("Tips and Shortcuts");
            MinWidth = 640;
            MinHeight = 380;
            FontFamily = Res<FontFamily>("AB.Font");
            Foreground = Res<Brush>("AB.Foreground");
            UiKit.Dark(this);
            UiKit.Standard(this);

            var root = new Grid();
            root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(264) });
            root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            _list.Margin = new Thickness(14, 18, 10, 14);
            root.Children.Add(new ScrollViewer { Content = _list, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Focusable = false });
            Grid.SetColumn(_page, 1);
            root.Children.Add(_page);
            Content = root;
            Show(Topics[0]);
        }

        private void Show(Topic topic)
        {
            _list.Children.Clear();
            foreach (var t in Topics)
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal };
                row.Children.Add(new TextBlock { Style = Res<Style>("AB.Glyph"), Text = t.Glyph, FontSize = 15, Width = 28, VerticalAlignment = VerticalAlignment.Center });
                row.Children.Add(new TextBlock { Style = Res<Style>("AB.Text"), Text = t.Title, FontSize = 13, TextWrapping = TextWrapping.NoWrap, FontWeight = t == topic ? FontWeights.SemiBold : FontWeights.Normal, VerticalAlignment = VerticalAlignment.Center });
                var b = new Button { Style = Res<Style>("AB.Button.MenuRow"), Content = row, Margin = new Thickness(0, 0, 0, 2), Background = t == topic ? Res<Brush>("AB.Secondary") : Brushes.Transparent };
                System.Windows.Automation.AutomationProperties.SetName(b, t.Title);
                b.Click += (_, _) => Show(t);
                _list.Children.Add(b);
            }
            var page = new StackPanel { Margin = new Thickness(26, 22, 34, 26), MaxWidth = 640, HorizontalAlignment = HorizontalAlignment.Left };
            page.Children.Add(new TextBlock { Text = topic.Title, FontFamily = Res<FontFamily>("AB.DisplayFont"), FontSize = 24, FontWeight = FontWeights.SemiBold });
            page.Children.Add(new TextBlock { Text = topic.Intro, FontSize = 13.5, Foreground = Res<Brush>("AB.MutedForeground"), TextWrapping = TextWrapping.Wrap, LineHeight = 20, Margin = new Thickness(0, 6, 0, 12) });
            bool both = topic.Tips.Any(t => t.Mac != null);
            if (both) page.Children.Add(Keyboards(topic));
            foreach (var given in topic.Tips)
            {
                var tip = both && _mac && given.Mac != null ? given with { Keys = given.Mac, More = given.MacMore } : given;
                var row = new Grid { Margin = new Thickness(0, 10, 0, 10) };
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
                words.Children.Add(new TextBlock { Text = tip.What, FontSize = 13.5, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
                if (tip.More != null) words.Children.Add(new TextBlock { Text = tip.More, FontSize = 12.5, Foreground = Res<Brush>("AB.MutedForeground"), TextWrapping = TextWrapping.Wrap, LineHeight = 18, Margin = new Thickness(0, 2, 0, 0) });
                row.Children.Add(words);
                if (tip.Keys != null) { var k = Keys(tip.Keys); Grid.SetColumn(k, 1); row.Children.Add(k); }
                page.Children.Add(new Border { BorderBrush = Res<Brush>("AB.Hairline"), BorderThickness = new Thickness(0, 1, 0, 0), Child = row });
            }
            _page.Content = page;
            _page.ScrollToTop();
        }

        private bool _mac;

        /// <summary>"Windows keyboard | Mac keyboard": the phone takes either, whichever computer the pointer comes from.</summary>
        private FrameworkElement Keyboards(Topic topic)
        {
            var row = new System.Windows.Controls.Primitives.UniformGrid { Rows = 1 };
            foreach (bool mac in new[] { false, true })
            {
                var b = new RadioButton { Style = Res<Style>("AB.Tab"), Content = mac ? Words.T("Mac keyboard") : Words.T("Windows keyboard"), IsChecked = mac == _mac, GroupName = "guide-keyboard" };
                b.Checked += (_, _) => { if (_mac != mac) { _mac = mac; Show(topic); } };
                row.Children.Add(b);
            }
            return new Border { Background = Res<Brush>("AB.Fill"), CornerRadius = new CornerRadius(10), Padding = new Thickness(3), Margin = new Thickness(0, 0, 0, 10), Width = 320, HorizontalAlignment = HorizontalAlignment.Left, Child = row };
        }

        /// <summary>The first time another computer's pointer comes to this PC: what it can do here. Once.</summary>
        public static void ShowFirstTime()
        {
            if (UiSettings.GuideSeen) return;
            UiSettings.GuideSeen = true;
            ShowNow();
        }

        private static FrameworkElement Keys(string keys)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(20, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
            bool each = keys.Contains('/'); // one key for each thing named, not a choice
            var ways = keys.Split(each ? '/' : '|');
            for (int i = 0; i < ways.Length; i++)
            {
                if (i > 0) row.Children.Add(new TextBlock { Text = each ? "·" : "or", FontSize = 12, Foreground = Res<Brush>("AB.MutedForeground"), Margin = new Thickness(8, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center });
                foreach (var k in ways[i].Split(' '))
                    row.Children.Add(new Border
                    {
                        Background = Res<Brush>("AB.Muted"), BorderBrush = Res<Brush>("AB.Border"), BorderThickness = new Thickness(1, 1, 1, 2), CornerRadius = new CornerRadius(5),
                        MinWidth = 26, Padding = new Thickness(7, 2, 7, 3), Margin = new Thickness(2, 0, 2, 0),
                        Child = new TextBlock { Text = k == "right⌘" ? "right ⌘" : k, FontSize = 12, HorizontalAlignment = HorizontalAlignment.Center },
                    });
            }
            System.Windows.Automation.AutomationProperties.SetName(row, keys.Replace("|", " or "));
            return row;
        }
    }
}
