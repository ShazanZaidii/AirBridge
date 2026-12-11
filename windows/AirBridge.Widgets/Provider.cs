using System.Text.Json.Nodes;
using Microsoft.Windows.Widgets.Providers;

namespace AirBridge.Widgets
{
    /// <summary>
    /// AirBridge's widgets on the Windows 11 Widgets board, like the Mac's Batteries and Screen Time widgets:
    /// - AirBridgeBatteries: each connected device's battery (a phone, a laptop PC), and this PC's.
    /// - AirBridgeScreenTime: today's screen time across your devices and the most used apps.
    /// What they show comes from AirBridge (%LOCALAPPDATA%\AirBridge\widgets.json, written whenever it changes); a pinned
    /// widget follows the file. Adaptive Cards, grey on the board's own background.
    /// </summary>
    public sealed class Provider : IWidgetProvider
    {
        /// <summary>The COM class the identity package's widget extension names (tools/make_widgets_package.py).</summary>
        public static readonly Guid Clsid = new("5B1E3C7A-9D2F-4A6E-8B1C-AE4F2D7C9013");
        public const string Batteries = "AirBridgeBatteries", ScreenTime = "AirBridgeScreenTime";

        /// <summary>Set when no widget is pinned any more (the program can leave).</summary>
        public static readonly ManualResetEvent Done = new(false);

        private static readonly object Gate = new();
        /// <summary>Pinned widgets: id → definition.</summary>
        private static readonly Dictionary<string, string> Running = new();
        private static FileSystemWatcher? _watch;
        private static System.Threading.Timer? _debounce;

        public static string DataPath => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "AirBridge", "widgets.json");

        public Provider()
        {
            // Widgets pinned before this process started.
            foreach (var info in WidgetManager.GetDefault().GetWidgetInfos() ?? Array.Empty<WidgetInfo>())
                lock (Gate) Running[info.WidgetContext.Id] = info.WidgetContext.DefinitionId;
            StartWatching();
            UpdateAll();
        }

        public void CreateWidget(WidgetContext widgetContext)
        {
            lock (Gate) Running[widgetContext.Id] = widgetContext.DefinitionId;
            Update(widgetContext.Id, widgetContext.DefinitionId);
        }

        public void DeleteWidget(string widgetId, string customState)
        {
            bool empty;
            lock (Gate) { Running.Remove(widgetId); empty = Running.Count == 0; }
            if (empty) Done.Set();
        }

        public void OnActionInvoked(WidgetActionInvokedArgs actionInvokedArgs)
        {
            // "Open AirBridge": started again, AirBridge shows its window (or starts, when it isn't running). Through the
            // shell, so it runs as itself and not under the widgets' package identity.
            if (actionInvokedArgs.Verb == "open")
            {
                try
                {
                    // Beside it (zip build), or in the package's AirBridge folder (installer build).
                    string exe = Path.Combine(AppContext.BaseDirectory, "AirBridge.exe");
                    if (!File.Exists(exe)) exe = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", "AirBridge", "AirBridge.exe"));
                    if (File.Exists(exe)) System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(exe) { UseShellExecute = true });
                }
                catch { }
            }
        }

        public void OnWidgetContextChanged(WidgetContextChangedArgs contextChangedArgs) =>
            Update(contextChangedArgs.WidgetContext.Id, contextChangedArgs.WidgetContext.DefinitionId);

        public void Activate(WidgetContext widgetContext) => Update(widgetContext.Id, widgetContext.DefinitionId);

        public void Deactivate(string widgetId) { }

        private static void StartWatching()
        {
            if (_watch != null) return;
            string dir = Path.GetDirectoryName(DataPath)!;
            Directory.CreateDirectory(dir);
            _watch = new FileSystemWatcher(dir, "widgets.json") { NotifyFilter = NotifyFilters.LastWrite | NotifyFilters.FileName | NotifyFilters.Size };
            FileSystemEventHandler changed = (_, _) => _debounce?.Change(300, Timeout.Infinite);
            _debounce = new System.Threading.Timer(_ => UpdateAll(), null, Timeout.Infinite, Timeout.Infinite);
            _watch.Changed += changed;
            _watch.Created += changed;
            _watch.Renamed += (_, _) => _debounce?.Change(300, Timeout.Infinite);
            _watch.EnableRaisingEvents = true;
        }

        private static void UpdateAll()
        {
            List<KeyValuePair<string, string>> list;
            lock (Gate) list = Running.ToList();
            foreach (var (id, def) in list) Update(id, def);
        }

        private static JsonObject ReadData()
        {
            try { return JsonNode.Parse(File.ReadAllText(DataPath)) as JsonObject ?? new JsonObject(); }
            catch { return new JsonObject(); }
        }

        private static void Update(string id, string definition)
        {
            var data = ReadData();
            var options = new WidgetUpdateRequestOptions(id)
            {
                Template = definition == ScreenTime ? Templates.ScreenTime : Templates.Batteries,
                Data = (definition == ScreenTime ? Templates.ScreenTimeData(data) : Templates.BatteriesData(data)).ToJsonString(),
            };
            try { WidgetManager.GetDefault().UpdateWidget(options); } catch { }
        }
    }
}
