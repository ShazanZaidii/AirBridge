using System;
using System.Linq;
using System.Text.Json.Nodes;
using AirBridge.Net;

int passed = 0, failed = 0;
void Check(string name, bool ok) { if (ok) passed++; else { failed++; Console.WriteLine("FAIL: " + name); } }
DateTime T(int d, int h, int m = 0, int s = 0) => new DateTime(2026, 11, d, h, m, s, DateTimeKind.Local);

var a = new ScreenTimeAccumulator();
a.Add("chrome.exe", "Google Chrome", T(22, 9, 50), T(22, 10, 20));
Check("30 minutes are counted", Math.Round(a.Days["2026-11-22"].Seconds) == 1800);
Check("split at the hour", Math.Round(a.Days["2026-11-22"].Hours[9]) == 600 && Math.Round(a.Days["2026-11-22"].Hours[10]) == 1200);
a.Add("chrome.exe", "Google Chrome", T(22, 23, 50), T(23, 0, 15));
Check("over midnight goes to both days", Math.Round(a.Days["2026-11-22"].Hours[23]) == 600 && Math.Round(a.Days["2026-11-23"].Hours[0]) == 900);
a.Add("code.exe", "Visual Studio Code", T(22, 14), T(22, 15));
Check("apps are kept apart", Math.Round(a.Days["2026-11-22"].Apps["code.exe"].Seconds) == 3600 && Math.Round(a.Days["2026-11-22"].Apps["chrome.exe"].Seconds) == 2400);
var gap = new ScreenTimeAccumulator(); gap.Add("x.exe", "X", T(22, 0), T(22, 12));
Check("one stretch counts at most 4 hours", Math.Round(gap.Days["2026-11-22"].Seconds) == 4 * 3600);
var none = new ScreenTimeAccumulator(); none.Add("x.exe", "X", T(22, 10), T(22, 9)); none.Add("", "", T(22, 9), T(22, 10));
Check("backwards time and an empty id count nothing", none.Days.Count == 0);
var old = new ScreenTimeAccumulator(); for (int d = 1; d <= 20; d++) old.Add("x.exe", "X", T(d, 10), T(d, 11));
old.Prune(7);
Check("prune keeps the newest 7 days", old.Days.Count == 7 && old.Days.Keys.Max() == "2026-11-20");

var msg = a.Message(T(22, 20));
Check("message type", (string)msg["t"]! == "screen_time");
var days = (JsonArray)msg["days"]!;
var today = days.Select(x => (JsonObject)x!).First(o => (string)o["day"]! == "2026-11-22");
Check("today has 24 hours", ((JsonArray)today["hours"]!).Count == 24 && (long)today["hours"]![9]! == 600);
var apps = (JsonArray)today["apps"]!;
Check("today's apps, most used first, with names", (string)apps[0]!["id"]! == "code.exe" && (string)apps[0]!["name"]! == "Visual Studio Code" && (long)apps[0]!["s"]! == 3600);
var tomorrow = days.Select(x => (JsonObject)x!).First(o => (string)o["day"]! == "2026-11-23");
Check("a day after today (clock moved back) carries only a total", tomorrow["hours"] == null && tomorrow["apps"] == null && (long)tomorrow["s"]! == 900);
var twoDays = new ScreenTimeAccumulator(); twoDays.Add("code.exe", "Code", T(21, 9), T(21, 10)); twoDays.Add("code.exe", "Code", T(22, 9), T(22, 9, 30));
var yday = ((JsonArray)twoDays.Message(T(22, 12))["days"]!).Select(x => (JsonObject)x!).First(o => (string)o["day"]! == "2026-11-21");
Check("earlier days carry their hours and apps too", ((JsonArray)yday["hours"]!).Count == 24 && (long)yday["hours"]![9]! == 3600 && (string)yday["apps"]![0]!["id"]! == "code.exe");
var lots = new ScreenTimeAccumulator(); for (int i = 0; i < 30; i++) lots.Add($"app{i}.exe", $"A{i}", T(22, 12, i), T(22, 12, i, 30 + i));
var lm = (JsonObject)((JsonArray)lots.Message(T(22, 13))["days"]!)[0]!;
Check("at most 20 apps", ((JsonArray)lm["apps"]!).Count == 20);
Check("top app ids for icons", string.Join(",", lots.TopAppIds(T(22, 13), 2)) == "app29.exe,app28.exe");
var many = new ScreenTimeAccumulator(); for (int d = 1; d <= 20; d++) many.Add("x.exe", "X", T(d, 10), T(d, 11));
Check("at most 14 days are sent", ((JsonArray)many.Message(T(20, 12))["days"]!).Count == 14);

var back = ScreenTimeAccumulator.FromJson(a.ToJson());
Check("saving and loading keeps every day and app", back.Days.Count == a.Days.Count && Math.Round(back.Days["2026-11-22"].Apps["code.exe"].Seconds) == 3600 && back.Days["2026-11-22"].Hours.Length == 24);
Check("a broken file loads as empty", ScreenTimeAccumulator.FromJson("{not json").Days.Count == 0 && ScreenTimeAccumulator.FromJson(null).Days.Count == 0);

Check("app id is the lower-case file name", ScreenTimeWire.AppId(@"C:\Program Files\Google\Chrome\Application\Chrome.EXE") == "chrome.exe");
Check("the lock screen is not an app", ScreenTimeWire.Ignored.Contains("LockApp.exe"));
var png = new byte[] { 0x89, 0x50, 0x4E, 0x47, 1, 2 };
Check("icon message", (string)ScreenTimeWire.IconMessage("chrome.exe", png)!["png"]! == Convert.ToBase64String(png));
Check("an oversized or empty icon is not sent", ScreenTimeWire.IconMessage("x", new byte[100 * 1024]) == null && ScreenTimeWire.IconMessage("x", Array.Empty<byte>()) == null);

// ---- receiving other devices' screen time (this PC as screentime_sink)
var board = new ScreenTimeBoard();
var now = new DateTime(2026, 11, 22, 12, 0, 0, DateTimeKind.Utc);
var phoneMsg = (JsonObject)JsonNode.Parse("""{"t":"screen_time","days":[{"day":"2026-11-21","s":30000},{"day":"2026-11-22","s":34200,"hours":[0,0,0,0,0,0,0,0,1800,2400,0,0,0,0,0,0,0,0,0,0,0,0,0,99999],"unlocks":41,"notifs":120,"first":25920,"apps":[{"id":"com.whatsapp","name":"WhatsApp","s":5400,"opens":38,"notifs":64,"cat":"social"},{"id":"com.android.chrome","name":"Chrome","s":1800,"cat":"nonsense"}]}]}""")!;
Check("a phone's screen time is taken", board.Apply("P", "Pixel", "android", phoneMsg, now));
var pd = board.Day("2026-11-22", new[] { "P" });
Check("day total, hours and extras", pd.Seconds == 34200 && pd.Hours[8] == 1800 && pd.Unlocks == 41 && pd.Notifs == 120);
Check("an hour is clamped", pd.Hours[23] == 3600);
Check("apps most used first, unknown category dropped", pd.Apps[0].Id == "com.whatsapp" && pd.Apps[0].Cat == "social" && pd.Apps[1].Cat == null);
Check("a day with only a total still works", board.Day("2026-11-21", new[] { "P" }).Seconds == 30000 && !board.Day("2026-11-21", new[] { "P" }).HasHours);
var pcMsg = (JsonObject)JsonNode.Parse("""{"t":"screen_time","days":[{"day":"2026-11-22","s":3600,"hours":[0,0,0,0,0,0,0,0,0,3600,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"apps":[{"id":"com.android.chrome","name":"Chrome","s":3600}]}]}""")!;
board.Apply("W", "Desk", "windows", pcMsg, now);
var all = board.Day("2026-11-22");
Check("every device together", all.Seconds == 37800 && all.Hours[9] == 2400 + 3600 && all.Apps.First(a => a.Id == "com.android.chrome").Seconds == 5400);
Check("same id on two devices is one app", all.Apps.Count(a => a.Id == "com.android.chrome") == 1);
board.Apply("P", "Pixel", "android", (JsonObject)JsonNode.Parse("""{"t":"screen_time","days":[{"day":"2026-11-22","s":40000}]}""")!, now);
Check("a day sent again replaces the old one", board.Day("2026-11-22", new[] { "P" }).Seconds == 40000 && board.Day("2026-11-22", new[] { "P" }).Apps.Count == 0);
Check("a broken message changes nothing", !board.Apply("P", "Pixel", "android", (JsonObject)JsonNode.Parse("""{"t":"screen_time","days":[{"day":"22-11-2026","s":1}]}""")!, now) && board.Day("2026-11-22", new[] { "P" }).Seconds == 40000);
var manyDays = new JsonArray(); for (int d = 0; d < 40; d++) manyDays.Add(new JsonObject { ["day"] = new DateTime(2026, 10, 1).AddDays(d).ToString("yyyy-MM-dd"), ["s"] = 60 });
board.Apply("Q", "Old", "android", new JsonObject { ["t"] = "screen_time", ["days"] = manyDays }, now);
Check("30 days kept per device", board.Devices["Q"].Days.Count == 30);
var week = board.Week(new DateTime(2026, 11, 22), new[] { "P" });
Check("week: 7 days, oldest first", week.Count == 7 && week[6].Day == "2026-11-22" && week[6].Seconds == 40000 && week[5].Seconds == 30000);
var round = ScreenTimeBoard.FromJson(board.ToJson());
Check("kept across restarts", round.Day("2026-11-22", new[] { "W" }).Hours[9] == 3600 && round.Devices["P"].Name == "Pixel");
board.Forget("Q");
Check("a forgotten device's numbers go", !board.Devices.ContainsKey("Q"));
Check("durations", ScreenTimeText.Duration(0) == "0 min" && ScreenTimeText.Duration(30) == "under a minute" && ScreenTimeText.Duration(2700) == "45 min" && ScreenTimeText.Duration(11520) == "3 h 12 min" && ScreenTimeText.Duration(7200) == "2 h");

// Windows 11 widgets: AirBridge's widgets.json and the cards' data made from it.
{
    var wb = new ScreenTimeBoard();
    var wnow = new DateTime(2026, 12, 11, 15, 0, 0);
    string wd = ScreenTimeAccumulator.DayKey(wnow);
    var wmsg = new System.Text.Json.Nodes.JsonObject
    {
        ["t"] = "screen_time", ["v"] = 1,
        ["days"] = new System.Text.Json.Nodes.JsonArray(new System.Text.Json.Nodes.JsonObject
        {
            ["day"] = wd, ["s"] = 5400,
            ["apps"] = new System.Text.Json.Nodes.JsonArray(
                new System.Text.Json.Nodes.JsonObject { ["id"] = "wa", ["name"] = "WhatsApp", ["s"] = 3000 },
                new System.Text.Json.Nodes.JsonObject { ["id"] = "yt", ["name"] = "YouTube", ["s"] = 2400 }),
        }),
    };
    bool merged = wb.Apply("P", "Pixel", "android", wmsg, DateTime.UtcNow);
    var feed = AirBridge.Phone.WidgetData.Build(new[]
    {
        ("Pixel", "android", (BatteryLevel?)new BatteryLevel(87, true)),
        ("Mac", "macos", (BatteryLevel?)new BatteryLevel(54, false)),
        ("Desktop", "windows", (BatteryLevel?)null),
    }, new BatteryLevel(72, false), wb, wnow);
    var bat = AirBridge.Widgets.Templates.BatteriesData(feed);
    var devs = bat["devices"]!.AsArray();
    Check("widgets: a device without a battery isn't listed, this PC is last", merged && devs.Count == 3 && (string)devs[2]!["name"]! == "This PC");
    Check("widgets: charging and kind", (string)devs[0]!["state"]! == "Charging" && (string)devs[1]!["state"]! == "Computer" && (int)devs[0]!["pct"]! == 87);
    Check("widgets: batteries not empty", (bool)bat["empty"]! == false);
    var st = AirBridge.Widgets.Templates.ScreenTimeData(feed);
    Check("widgets: today's total and devices", (string)st["total"]! == "1 h 30 min" && (string)st["devices"]! == "On 1 device");
    Check("widgets: most used app first", (string)st["apps"]![0]!["name"]! == "WhatsApp" && (string)st["apps"]![0]!["time"]! == "50 min");
    var wnone = AirBridge.Widgets.Templates.ScreenTimeData(new System.Text.Json.Nodes.JsonObject());
    var noBat = AirBridge.Widgets.Templates.BatteriesData(new System.Text.Json.Nodes.JsonObject());
    Check("widgets: nothing yet shows the empty lines", (bool)wnone["empty"]! && (string)wnone["total"]! == "0m" && (bool)noBat["empty"]!);

    // Bluetooth accessories in Batteries widget, deduplicated by normalized name.
    var accFeed = AirBridge.Phone.WidgetData.Build(
        new[] { ("Pixel", "android", (BatteryLevel?)new BatteryLevel(87, false)) },
        new BatteryLevel(72, false),
        wb,
        wnow,
        new[]
        {
            new BatteryAccessory("a1", "Sony WH-1000XM5", "headphones", 85, false),
            new BatteryAccessory("a2", "  sony   wh-1000xm5 ", "headphones", 80, false),
            new BatteryAccessory("a3", "Pixel Watch", "watch", 60, true),
            new BatteryAccessory("a4", "Mystery", "custom", 45, false),
            new BatteryAccessory("a5", "  ", "mouse", 50, false),
        });
    var accBat = AirBridge.Widgets.Templates.BatteriesData(accFeed);
    var accDevs = accBat["devices"]!.AsArray();
    Check("widgets: accessories appended and deduplicated by normalized name", accDevs.Count == 5);
    Check("widgets: accessory kind labels and charging state",
        (string)accDevs[2]!["name"]! == "Sony WH-1000XM5" && (string)accDevs[2]!["state"]! == "Headphones" && (int)accDevs[2]!["pct"]! == 85
        && (string)accDevs[3]!["name"]! == "Pixel Watch" && (string)accDevs[3]!["state"]! == "Charging" && (int)accDevs[3]!["pct"]! == 60
        && (string)accDevs[4]!["name"]! == "Mystery" && (string)accDevs[4]!["state"]! == "Accessory");

    Check("widgets: the card templates are JSON", System.Text.Json.Nodes.JsonNode.Parse(AirBridge.Widgets.Templates.Batteries) is System.Text.Json.Nodes.JsonObject
        && System.Text.Json.Nodes.JsonNode.Parse(AirBridge.Widgets.Templates.ScreenTime) is System.Text.Json.Nodes.JsonObject);
}

Console.WriteLine($"{passed} passed, {failed} failed");
return failed == 0 ? 0 : 1;
