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
        /// <summary>What the widgets show now, as widgets.json.</summary>
        public static JsonObject Build(IEnumerable<(string Name, string Platform, BatteryLevel? Battery)> devices, BatteryLevel? thisPc, ScreenTimeBoard board, DateTime today)
        {
            var batteries = new JsonArray();
            foreach (var d in devices)
                if (d.Battery is BatteryLevel b)
                    batteries.Add(new JsonObject { ["name"] = d.Name, ["pct"] = b.Pct, ["charging"] = b.Charging, ["kind"] = d.Platform == "android" || d.Platform == "ios" ? "Phone" : "Computer" });
            if (thisPc is BatteryLevel own)
                batteries.Add(new JsonObject { ["name"] = "This PC", ["pct"] = own.Pct, ["charging"] = own.Charging, ["kind"] = "Computer" });

            string key = ScreenTimeAccumulator.DayKey(today);
            var day = board.Day(key);
            var apps = new JsonArray();
            foreach (var a in day.Apps.OrderByDescending(x => x.Seconds).Take(4))
                apps.Add(new JsonObject { ["name"] = a.Name, ["time"] = ScreenTimeText.Duration(a.Seconds) });
            int counted = board.Devices.Count(dv => dv.Value.Days.ContainsKey(key) && dv.Value.Days[key].Seconds > 0);
            var st = new JsonObject
            {
                ["total"] = day.Seconds > 0 ? ScreenTimeText.Duration(day.Seconds) : "",
                ["devices"] = counted switch { 0 => "", 1 => "On 1 device", _ => $"Across {counted} devices" },
                ["apps"] = apps,
            };
            return new JsonObject { ["batteries"] = batteries, ["screen_time"] = st };
        }
    }
}
