using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json.Nodes;
using AirBridge.Net;

namespace AirBridge.Phone
{
    /// <summary>What AirBridge's Windows 11 widgets show (widgets.json, read by AirBridge.Widgets.exe). Pure, so it is tested.</summary>
    public static class WidgetData
    {
        private static string NormalizeName(string name) =>
            string.Join(" ", name.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries)).ToLowerInvariant();

        private static string AccessoryKindLabel(string? kind) =>
            DeviceBatteryWire.NormalizeAccessoryKind(kind) switch
            {
                "headphones" => "Headphones",
                "earbuds" => "Earbuds",
                "watch" => "Watch",
                "speaker" => "Speaker",
                "keyboard" => "Keyboard",
                "mouse" => "Mouse",
                _ => "Accessory",
            };

        /// <summary>What the widgets show now, as widgets.json.</summary>
        public static JsonObject Build(
            IEnumerable<(string Name, string Platform, BatteryLevel? Battery)> devices,
            BatteryLevel? thisPc,
            ScreenTimeBoard board,
            DateTime today,
            IEnumerable<BatteryAccessory>? accessories = null)
        {
            var batteries = new JsonArray();
            foreach (var d in devices)
                if (d.Battery is BatteryLevel b)
                    batteries.Add(new JsonObject { ["name"] = d.Name, ["pct"] = b.Pct, ["charging"] = b.Charging, ["kind"] = d.Platform == "android" || d.Platform == "ios" ? "Phone" : "Computer" });
            if (thisPc is BatteryLevel own)
                batteries.Add(new JsonObject { ["name"] = "This PC", ["pct"] = own.Pct, ["charging"] = own.Charging, ["kind"] = "Computer" });

            if (accessories != null)
            {
                var seen = new HashSet<string>(StringComparer.Ordinal);
                foreach (var a in accessories)
                {
                    string name = (a.Name ?? "").Trim();
                    string norm = NormalizeName(name);
                    if (norm.Length == 0 || !seen.Add(norm)) continue;
                    batteries.Add(new JsonObject
                    {
                        ["name"] = name,
                        ["pct"] = Math.Clamp(a.Pct, 0, 100),
                        ["charging"] = a.Charging,
                        ["kind"] = AccessoryKindLabel(a.Kind),
                    });
                }
            }

            string key = ScreenTimeAccumulator.DayKey(today);
            var day = board.Day(key);
            var apps = new JsonArray();
            foreach (var a in day.Apps.OrderByDescending(x => x.Seconds).Take(4))
                apps.Add(new JsonObject { ["name"] = a.Name, ["time"] = ScreenTimeText.Duration(a.Seconds) });
            int counted = board.Devices.Count(dv => dv.Value.Days.ContainsKey(key) && dv.Value.Days[key].Seconds > 0);
            var st = new JsonObject
            {
                ["total"] = day.Seconds > 0 ? ScreenTimeText.Duration(day.Seconds) : "",
                ["devices"] = counted switch { 0 => "", 1 => Words.T("On 1 device"), _ => Words.T("Across {0} devices", counted) },
                ["apps"] = apps,
            };
            return new JsonObject { ["batteries"] = batteries, ["screen_time"] = st };
        }
    }
}
