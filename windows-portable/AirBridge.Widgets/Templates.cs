using System;
using System.Linq;
using System.Text.Json.Nodes;

namespace AirBridge.Widgets
{
    /// <summary>The widgets' Adaptive Card templates and the data they bind to (from AirBridge's widgets.json). Pure.</summary>
    public static class Templates
    {
        /// <summary>Each device's battery: its name, the level as a bar and a number, "Charging" when it is.</summary>
        public const string Batteries = """
        {
          "type": "AdaptiveCard",
          "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
          "version": "1.5",
          "body": [
            {
              "type": "Container",
              "$data": "${devices}",
              "spacing": "Small",
              "items": [
                {
                  "type": "ColumnSet",
                  "columns": [
                    { "type": "Column", "width": "stretch", "items": [
                      { "type": "TextBlock", "text": "${name}", "weight": "Bolder", "size": "Small", "wrap": false },
                      { "type": "TextBlock", "text": "${state}", "isSubtle": true, "size": "Small", "spacing": "None", "wrap": false }
                    ] },
                    { "type": "Column", "width": "auto", "verticalContentAlignment": "Center", "items": [
                      { "type": "TextBlock", "text": "${pct}%", "size": "Medium", "weight": "Bolder" }
                    ] }
                  ]
                }
              ]
            },
            {
              "type": "TextBlock",
              "text": "No device with a battery is connected. Open AirBridge to connect your phone.",
              "isVisible": "${empty}",
              "wrap": true,
              "isSubtle": true,
              "size": "Small"
            }
          ],
          "actions": [ { "type": "Action.Execute", "title": "Open AirBridge", "verb": "open" } ]
        }
        """;

        /// <summary>Today's screen time across devices, the most used apps.</summary>
        public const string ScreenTime = """
        {
          "type": "AdaptiveCard",
          "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
          "version": "1.5",
          "body": [
            { "type": "TextBlock", "text": "Today", "isSubtle": true, "size": "Small" },
            { "type": "TextBlock", "text": "${total}", "size": "ExtraLarge", "weight": "Bolder", "spacing": "None" },
            { "type": "TextBlock", "text": "${devices}", "isSubtle": true, "size": "Small", "spacing": "None", "wrap": true },
            {
              "type": "Container",
              "$data": "${apps}",
              "spacing": "Small",
              "items": [
                { "type": "ColumnSet", "columns": [
                  { "type": "Column", "width": "stretch", "items": [ { "type": "TextBlock", "text": "${name}", "size": "Small", "wrap": false } ] },
                  { "type": "Column", "width": "auto", "items": [ { "type": "TextBlock", "text": "${time}", "size": "Small", "isSubtle": true } ] }
                ] }
              ]
            },
            { "type": "TextBlock", "text": "No screen time yet. Turn on Screen Time in AirBridge on your phone.", "isVisible": "${empty}", "wrap": true, "isSubtle": true, "size": "Small" }
          ]
        }
        """;

        private static string Str(JsonNode? n, string k) => n?[k] is JsonValue v && v.TryGetValue(out string? s) ? s ?? "" : "";

        public static JsonObject BatteriesData(JsonObject feed)
        {
            var devices = new JsonArray();
            if (feed["batteries"] is JsonArray list)
                foreach (var d in list)
                {
                    int pct = d?["pct"] is JsonValue p && p.TryGetValue(out int x) ? Math.Clamp(x, 0, 100) : 0;
                    bool charging = d?["charging"] is JsonValue c && c.TryGetValue(out bool b) && b;
                    devices.Add(new JsonObject { ["name"] = Str(d, "name"), ["pct"] = pct, ["state"] = charging ? "Charging" : Str(d, "kind") });
                }
            return new JsonObject { ["devices"] = devices, ["empty"] = devices.Count == 0 };
        }

        public static JsonObject ScreenTimeData(JsonObject feed)
        {
            var st = feed["screen_time"] as JsonObject;
            var apps = new JsonArray();
            if (st?["apps"] is JsonArray list)
                foreach (var a in list.Take(4)) apps.Add(new JsonObject { ["name"] = Str(a, "name"), ["time"] = Str(a, "time") });
            string total = Str(st, "total");
            return new JsonObject
            {
                ["total"] = total.Length > 0 ? total : "0m",
                ["devices"] = Str(st, "devices"),
                ["apps"] = apps,
                ["empty"] = total.Length == 0,
            };
        }
    }
}
