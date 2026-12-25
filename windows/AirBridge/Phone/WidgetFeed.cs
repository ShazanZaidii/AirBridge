using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Text.Json.Nodes;
using System.Threading;
using AirBridge.Net;
using Windows.Management.Deployment;

namespace AirBridge.Phone
{
    /// <summary>
    /// AirBridge's Windows 11 widgets (Batteries, Screen Time), the PC's answer to the Mac's Notification Center widgets.
    /// The widgets themselves are AirBridge.Widgets.exe; this side keeps %LOCALAPPDATA%\AirBridge\widgets.json current
    /// (connected devices' batteries and this PC's, today's screen time across devices). Only the signed installer (MSIX)
    /// build can show them: the Widgets board loads widgets from packaged apps, and the one-file build can't get a package
    /// identity without a code-signing certificate (Phone/PackageIdentity.cs).
    /// </summary>
    public static class WidgetFeed
    {
        private const int FirstWidgetsBuild = 22621;
        private static Timer? _timer, _debounce;
        private static string _last = "";
        private static int _started;


        public static string DataPath => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "AirBridge", "widgets.json");

        /// <summary>The installer (MSIX) build: its own package declares the widgets (AirBridge.Package), nothing to register.</summary>
        public static bool InInstallerBuild
        {
            get
            {
                try { return PackageIdentity.Has && Windows.ApplicationModel.Package.Current.Id.Name != "AirBridge.Identity"; }
                catch { return false; }
            }
        }

        /// <summary>The widgets can work here: the installer build on Windows 11 22H2 or later.</summary>
        public static bool Supported
        {
            get
            {
                try { return Environment.OSVersion.Version.Build >= FirstWidgetsBuild && InInstallerBuild; }
                catch { return false; }
            }
        }

        /// <summary>On a PC where the widgets can work: registers them, then keeps their data current (on a change, and
        /// every minute for this PC's battery and the time of day). Elsewhere it does nothing.</summary>
        public static void Start() => ThreadPool.QueueUserWorkItem(_ =>
        {
            // Again after the Windows App Runtime was installed (setup guide): starts once it can work.
            if (!Supported || Interlocked.Exchange(ref _started, 1) == 1) return;
            DeviceBatteryStore.Changed += Soon;
            ScreenTimeShown.Changed += Soon;
            _debounce = new Timer(_ => Write(), null, Timeout.Infinite, Timeout.Infinite);
            _timer = new Timer(_ => Write(), null, TimeSpan.Zero, TimeSpan.FromMinutes(1));
        });

        private static void Soon() => _debounce?.Change(1500, Timeout.Infinite);

        private static void Write()
        {
            try
            {
                var peerList = PeerBus.Peers();
                var peers = peerList.Select(p => (p.Name, p.Platform, DeviceBatteryStore.Get(p.Id)));
                var accessories = DeviceBatteryStore.AllAccessories(peerList.Select(p => p.Id));
                var json = WidgetData.Build(peers, PcBatterySharer.Read(), ScreenTimeShown.Snapshot(), DateTime.Now, accessories).ToJsonString();
                if (json == _last) return;
                _last = json;
                Directory.CreateDirectory(Path.GetDirectoryName(DataPath)!);
                string tmp = DataPath + ".tmp";
                File.WriteAllText(tmp, json);
                File.Move(tmp, DataPath, overwrite: true);
            }
            catch (Exception ex) { Log.Warn($"Widgets: couldn't write their data ({ex.Message})"); }
        }
    }
}
