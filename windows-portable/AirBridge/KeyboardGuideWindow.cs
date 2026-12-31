using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AirBridge.Input;

namespace AirBridge
{
    /// <summary>
    /// Shown the first time a computer of a kind is shown full screen (and from the window's keyboard menu): how this PC's
    /// keys work there, the switch to capture the keyboard, and how to give it back.
    /// </summary>
    internal sealed class KeyboardGuideWindow : Window
    {
        private readonly string _platform;
        private readonly StackPanel _rows = new();

        public KeyboardGuideWindow(string name, string platform)
        {
            _platform = platform;
            Title = (Words.T("Your keyboard on") + " ") + name;
            Width = 680; SizeToContent = SizeToContent.Height; MaxHeight = SystemParameters.WorkArea.Height - 24;
            UiKit.Dark(this);
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            ResizeMode = ResizeMode.NoResize;
            Topmost = true;
            Background = new SolidColorBrush(Color.FromRgb(0x1C, 0x1C, 0x1E));
            Foreground = Brushes.White;
            string system = platform == "macos" ? "Mac" : platform == "linux" ? "Linux" : "Windows";
            var muted = new SolidColorBrush(Color.FromArgb(0xB3, 0xFF, 0xFF, 0xFF));

            var root = new StackPanel { Margin = new Thickness(24) };
            root.Children.Add(new TextBlock { Text = (Words.T("Your keyboard on") + " ") + name, FontSize = 20, FontWeight = FontWeights.SemiBold });
            root.Children.Add(new TextBlock { Text = Words.T("This PC's keys, working the {0} way.", system), Foreground = muted, FontSize = 13, Margin = new Thickness(0, 4, 0, 16) });

            var capture = new CheckBox { IsChecked = UiSettings.CaptureKeyboard, Foreground = Brushes.White, FontSize = 13, Margin = new Thickness(0, 0, 0, 4),
                Content = Words.T("Capture the keyboard in full screen") };
            var captureHint = new TextBlock { Foreground = muted, FontSize = 12, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(22, 0, 0, 14) };
            void CaptureText() => captureHint.Text = capture.IsChecked == true
                ? Words.T("The Windows key, Alt+Tab and every other shortcut go to {0}.", name)
                : Words.T("Typing works; shortcuts this PC uses itself (the Windows key, Alt+Tab) stay on this PC.");
            CaptureText();
            capture.Click += (_, _) => { UiSettings.CaptureKeyboard = capture.IsChecked == true; CaptureText(); };
            root.Children.Add(capture);
            root.Children.Add(captureHint);

            var home = new RadioButton { Content = Words.T("Shortcuts like this PC"), IsChecked = UiSettings.ShortcutsLikeThisPc, Foreground = Brushes.White, Margin = new Thickness(0, 0, 18, 0) };
            var printed = new RadioButton { Content = Words.T("Keys as printed"), IsChecked = !UiSettings.ShortcutsLikeThisPc, Foreground = Brushes.White };
            home.Checked += (_, _) => { UiSettings.ShortcutsLikeThisPc = true; FillRows(); };
            printed.Checked += (_, _) => { UiSettings.ShortcutsLikeThisPc = false; FillRows(); };
            var style = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 12) };
            style.Children.Add(home); style.Children.Add(printed);
            root.Children.Add(style);

            root.Children.Add(new Border { Child = _rows, CornerRadius = new CornerRadius(10), BorderThickness = new Thickness(1),
                BorderBrush = new SolidColorBrush(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)), Margin = new Thickness(0, 0, 0, 14) });
            FillRows();

            root.Children.Add(new TextBlock { Foreground = muted, FontSize = 12, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 16),
                Text = Words.T("Press Esc three times to leave full screen. Ctrl+Alt on their own only give the keyboard back to this PC; click the screen to capture it again. Leaving full screen gives it back too. Ctrl+Alt+Del can't be captured: the keyboard menu on the window's bar sends it. These choices are also in AirBridge's settings.") });
            var done = new Button { Content = Words.T("Done"), IsDefault = true, Padding = new Thickness(18, 6, 18, 6), HorizontalAlignment = HorizontalAlignment.Right };
            done.Click += (_, _) => Close();
            root.Children.Add(done);
            Content = root;
            UiSettings.SetKeyGuideShown(platform);
        }

        private void FillRows()
        {
            _rows.Children.Clear();
            var style = UiSettings.ShortcutsLikeThisPc ? KeyStyle.Home : KeyStyle.Printed;
            int i = 0;
            foreach (var (here, there) in KeyChords.GuideRows(_platform, style))
            {
                var g = new Grid { Background = i++ % 2 == 0 ? new SolidColorBrush(Color.FromArgb(0x0A, 0xFF, 0xFF, 0xFF)) : Brushes.Transparent };
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(190) });
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                var a = new TextBlock { Text = here, FontSize = 12, FontWeight = FontWeights.Medium, Margin = new Thickness(12, 7, 8, 7) };
                var b = new TextBlock { Text = there, FontSize = 12, Foreground = new SolidColorBrush(Color.FromArgb(0xB3, 0xFF, 0xFF, 0xFF)), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 7, 12, 7) };
                Grid.SetColumn(b, 1);
                g.Children.Add(a); g.Children.Add(b);
                _rows.Children.Add(g);
            }
        }
    }
}
