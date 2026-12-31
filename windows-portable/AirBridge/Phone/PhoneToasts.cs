using System;
using System.Collections.Generic;
using System.Linq;
using System.Security;
using System.Security.Cryptography;
using System.Text;
using System.Windows;
using AirBridge.Net;
using Windows.Data.Xml.Dom;
using Windows.UI.Notifications;

namespace AirBridge.Phone
{
    /// <summary>
    /// Phone notifications as Windows toasts (WinRT ToastNotificationManager), with a reply box when the phone's
    /// notification takes a reply. The one-file app has no package identity, so it registers itself for this user under
    /// <see cref="AppId"/> with its name and icon. If Windows refuses even that: a tray balloon without buttons, and the
    /// "Phone notifications" window still offers reply and clear.
    /// Activation is handled through the toast object's events while AirBridge runs (no COM activator).
    /// </summary>
    public static class PhoneToasts
    {
        private static ToastNotifier? _notifier;
        /// <summary>Live toasts by notification id (their events must stay subscribed).</summary>
        private static readonly Dictionary<string, ToastNotification> Live = new();

        public static void Init()
        {
            try
            {
                if (Win32.IsPackaged) _notifier = ToastNotificationManager.CreateToastNotifier();
                else
                {
                    // Portable ZIP build: skip HKCU AppUserModelId registration and fall back to tray balloons.
                    _notifier = null;
                    Log.Info("notifications: portable build, using tray balloons (no registry write)");
                    return;
                }
                Log.Info("notifications: shown by Windows itself");
            }
            catch (Exception ex) { Log.Warn($"Toasts unavailable: {ex.GetType().Name} 0x{ex.HResult:X8} {ex.Message}"); _notifier = null; return; }
            try
            {
                if (_notifier.Setting != NotificationSetting.Enabled) Log.Warn($"Windows doesn't show AirBridge's notifications: {_notifier.Setting}");
            }
            catch { } // not known before the first one
        }

        [System.Runtime.InteropServices.DllImport("ntdll.dll")]
        private static extern int NtQueryWnfStateData(ref ulong name, IntPtr type, IntPtr scope, out uint stamp, out uint value, ref uint size);

        /// <summary>Do Not Disturb is on in Windows: notifications arrive, but without a banner. (Windows has no official way to ask;
        /// this is the state its own bell shows. Not known = no.)</summary>
        public static bool DoNotDisturb
        {
            get
            {
                try
                {
                    ulong name = 0xD83063EA3BF1C75UL; // WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED
                    uint size = 4;
                    return NtQueryWnfStateData(ref name, IntPtr.Zero, IntPtr.Zero, out _, out uint on, ref size) == 0 && (on == 1 || on == 2);
                }
                catch { return false; }
            }
        }

        private const string AppId = "ShazanZaidii.AirBridge";

        /// <summary>For the uninstaller.</summary>
        public static void Unregister() => Microsoft.Win32.Registry.CurrentUser.DeleteSubKeyTree(@"Software\Classes\AppUserModelId\" + AppId, throwOnMissingSubKey: false);

        /// <summary>Tells Windows who the notifications are from (this user only, nothing outside AirBridge's own key).</summary>
        private static void Register()
        {
            string icon = System.IO.Path.Combine(Log.Dir, "notification.png");
            try
            {
                // The largest picture in the app's own icon.
                using var s = typeof(PhoneToasts).Assembly.GetManifestResourceStream("icon.ico");
                if (s != null)
                {
                    var frames = System.Windows.Media.Imaging.BitmapDecoder.Create(s, System.Windows.Media.Imaging.BitmapCreateOptions.None, System.Windows.Media.Imaging.BitmapCacheOption.OnLoad).Frames;
                    var png = new System.Windows.Media.Imaging.PngBitmapEncoder();
                    png.Frames.Add(frames.OrderByDescending(x => x.PixelWidth).First());
                    using var f = System.IO.File.Create(icon);
                    png.Save(f);
                }
                else if (Environment.ProcessPath is string exe && System.Drawing.Icon.ExtractAssociatedIcon(exe) is { } ico)
                    using (ico) using (var bmp = ico.ToBitmap()) bmp.Save(icon, System.Drawing.Imaging.ImageFormat.Png);
            }
            catch (Exception ex) { Log.Info("notification icon: " + ex.Message); }
            using var key = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(@"Software\Classes\AppUserModelId\" + AppId);
            key.SetValue("DisplayName", "AirBridge");
            if (System.IO.File.Exists(icon)) key.SetValue("IconUri", icon);
        }

        /// <summary>A short message of AirBridge's own. False: Windows can't, use the tray balloon.</summary>
        public static bool Plain(string title, string text)
        {
            if (_notifier == null) return false;
            try
            {
                var doc = new XmlDocument();
                doc.LoadXml($"<toast><visual><binding template=\"ToastGeneric\"><text>{X(title)}</text><text>{X(text)}</text></binding></visual></toast>");
                _notifier.Show(new ToastNotification(doc) { ExpirationTime = DateTimeOffset.Now.AddHours(1) });
                return true;
            }
            catch (Exception ex) { Log.Warn($"Toast failed: {ex.Message}"); return false; }
        }

        private static string Hash(string s)
        {
            var b = SHA256.HashData(Encoding.UTF8.GetBytes(s));
            return Convert.ToHexString(b, 0, 8).ToLowerInvariant();
        }

        private static string X(string s) => SecurityElement.Escape(s) ?? "";
        private static string Arg(string action, string id) => X($"a={action}&id={Uri.EscapeDataString(id)}");

        /// <summary>UI thread.</summary>
        public static void Show(PhoneNotif n, string phoneName, string? iconPath, bool sound)
        {
            if (_notifier == null)
            {
                App.Notify($"{n.App}: {n.Headline}", n.Body.Length > 200 ? n.Body.Substring(0, 199) + "…" : n.Body);
                return;
            }
            try
            {
                var xml = new StringBuilder();
                // The banner leaves by itself after a few seconds and waits in the notification centre. An alarm or a timer stays on
                // screen until it is answered, as on the phone. (Calls have their own window.)
                string stays = n.Cat == "alarm" ? " scenario=\"reminder\"" : "";
                xml.Append($"<toast launch=\"{Arg("open", n.Id)}\" activationType=\"foreground\"{stays}>");
                xml.Append("<visual><binding template=\"ToastGeneric\">");
                xml.Append($"<text hint-maxLines=\"1\">{X(n.Headline)}</text>");
                xml.Append($"<text>{X(n.Body)}</text>");
                string attribution = n.Conv != null && n.Conv != n.Title ? $"{n.App} · {n.Conv}" : $"{n.App} · {phoneName}";
                xml.Append($"<text placement=\"attribution\">{X(attribution)}</text>");
                if (iconPath != null)
                    xml.Append($"<image placement=\"appLogoOverride\" src=\"{X(new Uri(iconPath).AbsoluteUri)}\"/>");
                xml.Append("</binding></visual><actions>");
                if (n.CanReply)
                {
                    xml.Append($"<input id=\"reply\" type=\"text\" placeHolderContent=\"{X(Words.T("Message"))}\"/>");
                    xml.Append($"<action content=\"{X(Words.T("Send"))}\" arguments=\"{Arg("reply", n.Id)}\" hint-inputId=\"reply\" activationType=\"foreground\"/>");
                }
                xml.Append($"<action content=\"{X(Words.T("Clear"))}\" arguments=\"{Arg("dismiss", n.Id)}\" activationType=\"foreground\"/>");
                xml.Append("</actions>");
                if (!sound) xml.Append("<audio silent=\"true\"/>");
                xml.Append("</toast>");

                var doc = new XmlDocument();
                doc.LoadXml(xml.ToString());
                var toast = new ToastNotification(doc) { Tag = Hash(n.Id), Group = Hash(n.PhoneId) };
                string id = n.Id;
                toast.Activated += (_, args) =>
                {
                    string? a = null, text = null;
                    if (args is ToastActivatedEventArgs ta)
                    {
                        foreach (var part in (ta.Arguments ?? "").Split('&'))
                            if (part.StartsWith("a=", StringComparison.Ordinal)) a = part.Substring(2);
                        if (ta.UserInput != null && ta.UserInput.TryGetValue("reply", out object? v)) text = v as string;
                    }
                    string action = a ?? "open";
                    Application.Current?.Dispatcher.BeginInvoke(new Action(() => PhoneNotifHub.OnToast(id, action, text)));
                };
                toast.Dismissed += (_, args) =>
                {
                    if (args.Reason != ToastDismissalReason.UserCanceled) return;
                    Application.Current?.Dispatcher.BeginInvoke(new Action(() =>
                    {
                        Live.Remove(id);
                        if (PhoneNotifHub.Store.Items.ContainsKey(id) && PhoneNotifHub.IsConnected(n.PhoneId)) PhoneNotifHub.OnToast(id, "dismiss", null);
                    }));
                };
                Live[id] = toast;
                toast.Failed += (_, args) => Log.Warn($"Windows didn't show a notification: 0x{args.ErrorCode?.HResult:X8}");
                _notifier.Show(toast);
            }
            catch (Exception ex)
            {
                Log.Warn($"Toast failed: {ex.Message}");
                App.Notify($"{n.App}: {n.Headline}", n.Body);
            }
        }

        /// <summary>UI thread.</summary>
        public static void Remove(string id)
        {
            if (!Live.Remove(id, out var toast) || _notifier == null) return;
            try
            {
                if (Win32.IsPackaged) ToastNotificationManager.History.Remove(toast.Tag, toast.Group);
                else ToastNotificationManager.History.Remove(toast.Tag, toast.Group, AppId);
            }
            catch (Exception ex) { Log.Warn($"Toast removal failed: {ex.Message}"); }
        }
    }
}
