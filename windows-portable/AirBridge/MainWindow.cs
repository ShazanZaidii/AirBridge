using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace AirBridge
{
    /// <summary>
    /// AirBridge as an ordinary window (Start menu, double-click on the tray icon): the same content as the tray menu,
    /// in a resizable window. Built when asked for, released when closed.
    /// </summary>
    public sealed class MainWindow : Window
    {
        public MainWindow()
        {
            Title = "AirBridge";
            MinWidth = 700;
            MinHeight = 420;
            UiKit.Standard(this);
            UiKit.Dark(this);
            UiKit.Glass(this);
            var content = new TrayPopupControl { Embedded = true };
            content.RequestClose += () => { /* stays open: it is a window, not a menu */ };
            Content = new ScrollViewer { Style = (Style)Application.Current.FindResource("AB.ScrollViewer"), Content = content };
            Closed += (_, _) => { content.Detach(); UiKit.TrimMemory(force: true); };
        }
    }
}
