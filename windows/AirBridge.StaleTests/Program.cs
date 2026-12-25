using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Nodes;
using AirBridge.Net;

internal static class Program
{
    private static int _passed, _failed;

    private static void Check(string name, bool ok)
    {
        if (ok) _passed++;
        else { _failed++; Console.WriteLine("FAIL: " + name); }
    }

    private static StaleDevices.Entry E(string id, string name = "V2404", string plat = "android", string? hw = null) => new(id, name, plat, hw);
    private static HashSet<string> Ids(IEnumerable<StaleDevices.Entry> e) => e.Select(x => x.Id).ToHashSet();
    private static HashSet<string> None() => new();

    public static int Main()
    {
        // superseded: the same physical device under an older install
        var paired = new List<StaleDevices.Entry> { E("old1", hw: "H"), E("old2", hw: "H"), E("new", hw: "H"), E("other", hw: "OTHER"), E("legacy") };
        Check("same fingerprint, other ids are superseded", Ids(StaleDevices.Superseded("new", "H", paired, None())).SetEquals(new[] { "old1", "old2" }));
        Check("a different fingerprint is kept even with the same name", !Ids(StaleDevices.Superseded("new", "H", paired, None())).Contains("other"));
        Check("no fingerprint is never guessed at", !Ids(StaleDevices.Superseded("new", "H", paired, None())).Contains("legacy"));
        Check("nothing without a fingerprint from the device", StaleDevices.Superseded("new", null, paired, None()).Count == 0);
        Check("an entry saved under the device's older fingerprint is an earlier install too",
              Ids(StaleDevices.Superseded("new2", "NEW", paired, None(), new[] { "H" })).SetEquals(new[] { "old1", "old2", "new" }));
        Check("an entry connected right now is left alone", Ids(StaleDevices.Superseded("new", "H", paired, new HashSet<string> { "old1" })).SetEquals(new[] { "old2" }));
        var twins = new List<StaleDevices.Entry> { E("a", "My phone", hw: "H1"), E("b", "My phone", hw: "H2") };
        Check("two devices with one name are both kept", StaleDevices.Superseded("b", "H2", twins, None()).Count == 0);

        // candidates: older entries without a fingerprint, only to ask about
        var me = E("new", hw: "H");
        var legacy = new List<StaleDevices.Entry> { E("l1"), E("l2"), E("lava", "LAVA LXX516"), E("mac", "V2404", "macos"), E("withhw", hw: "X"), E("live") };
        var live = new HashSet<string> { "live" };
        Check("same kind and name, no fingerprint: offered", Ids(StaleDevices.Candidates(me, legacy, live, None())).SetEquals(new[] { "l1", "l2" }));
        Check("a different name is not offered", !Ids(StaleDevices.Candidates(me, legacy, None(), None())).Contains("lava"));
        Check("a different kind of device is not offered", !Ids(StaleDevices.Candidates(me, legacy, None(), None())).Contains("mac"));
        Check("an entry with a fingerprint is not offered", !Ids(StaleDevices.Candidates(me, legacy, None(), None())).Contains("withhw"));
        Check("a connected entry is not offered", !Ids(StaleDevices.Candidates(me, legacy, live, None())).Contains("live"));
        Check("kept entries are not offered again", Ids(StaleDevices.Candidates(me, legacy, live, new HashSet<string> { "l1" })).SetEquals(new[] { "l2" }));

        // the battery wire (§14)
        var msg = DeviceBatteryWire.Message(new BatteryLevel(87, true));
        Check("message type", (string?)msg["t"] == "dev_battery");
        Check("message round-trips", DeviceBatteryWire.Parse(msg) == new BatteryLevel(87, true));
        Check("not charging by default", DeviceBatteryWire.Parse(new JsonObject { ["pct"] = 40 }) == new BatteryLevel(40, false));
        Check("a level above 100 is refused", DeviceBatteryWire.Parse(new JsonObject { ["pct"] = 400 }) is null);
        Check("a negative level is refused", DeviceBatteryWire.Parse(new JsonObject { ["pct"] = -1 }) is null);
        Check("a message without a level is refused", DeviceBatteryWire.Parse(new JsonObject { ["charging"] = true }) is null);

        // optional Bluetooth accessories inside dev_battery (§14)
        var withAcc = (JsonObject)JsonNode.Parse("""
            {"t":"dev_battery","pct":82,"charging":false,"accessories":[
                {"id":"bt-1","name":"Sony WH-1000XM5","kind":"headphones","pct":80,"charging":false},
                {"id":"","name":"AirPods Pro","kind":"EARBUDS","pct":65,"charging":true},
                {"id":"bad-pct","name":"Broken","kind":"watch","pct":120},
                {"id":"empty-name","name":"  ","kind":"mouse","pct":50},
                {"id":"other","name":"Stylus","kind":"pen","pct":90}
            ]}
            """)!;
        Check("dev_battery with accessories still parses main level", DeviceBatteryWire.Parse(withAcc) == new BatteryLevel(82, false));
        var parsedAcc = DeviceBatteryWire.ParseAccessories(withAcc);
        Check("valid accessories parsed and invalid entries skipped", parsedAcc.Count == 3);
        Check("accessory fields and normalized kind",
            parsedAcc[0] == new BatteryAccessory("bt-1", "Sony WH-1000XM5", "headphones", 80, false)
            && parsedAcc[1] == new BatteryAccessory("AirPods Pro", "AirPods Pro", "earbuds", 65, true)
            && parsedAcc[2] == new BatteryAccessory("other", "Stylus", "accessory", 90, false));
        Check("missing accessories yields empty list", DeviceBatteryWire.ParseAccessories(msg).Count == 0);

        // Windows' power status → a level (null on a desktop)
        Check("a desktop (flag 128) sends nothing", PcBatteryStatus.From(128, 100) is null);
        Check("an unknown percentage sends nothing", PcBatteryStatus.From(0, 255) is null);
        Check("discharging at 63%", PcBatteryStatus.From(0, 63) == new BatteryLevel(63, false));
        Check("charging (flag 8) at 42%", PcBatteryStatus.From(8, 42) == new BatteryLevel(42, true));
        Check("high + charging flags combine", PcBatteryStatus.From(1 | 8, 99) == new BatteryLevel(99, true));

        // inactive device expiration (30-day rule + LastSeenUtc fallback to PairedAt)
        var now = new DateTime(2026, 12, 25, 12, 0, 0, DateTimeKind.Utc);
        long Ms(DateTime dt) => new DateTimeOffset(dt).ToUnixTimeMilliseconds();
        var records = new List<PeerRecord>
        {
            new() { Id = "fresh-seen", PairedAt = Ms(now.AddDays(-90)), LastSeenUtc = now.AddDays(-5) },
            new() { Id = "exact-30d", PairedAt = Ms(now.AddDays(-90)), LastSeenUtc = now.AddDays(-30) },
            new() { Id = "expired-seen", PairedAt = Ms(now.AddDays(-90)), LastSeenUtc = now.AddDays(-30).AddSeconds(-1) },
            new() { Id = "legacy-fresh", PairedAt = Ms(now.AddDays(-10)), LastSeenUtc = null },
            new() { Id = "legacy-expired", PairedAt = Ms(now.AddDays(-31)), LastSeenUtc = null },
            new() { Id = "no-timestamps", PairedAt = 0, LastSeenUtc = null },
        };
        var expired = StaleDevices.FindExpired(records, now);
        Check("only peers older than 30 days expire", expired.ToHashSet().SetEquals(new[] { "expired-seen", "legacy-expired" }));
        Check("recent LastSeenUtc overrides old PairedAt", !expired.Contains("fresh-seen"));
        Check("exactly 30 days is not yet expired", !expired.Contains("exact-30d"));
        Check("null LastSeenUtc falls back to fresh PairedAt", !expired.Contains("legacy-fresh"));
        Check("null LastSeenUtc falls back to old PairedAt", expired.Contains("legacy-expired"));
        Check("zero timestamps never expire blindly", !expired.Contains("no-timestamps"));
        Check("custom days threshold (7 days) works",
              StaleDevices.FindExpired(records, now, days: 7).ToHashSet().SetEquals(new[] { "exact-30d", "expired-seen", "legacy-fresh", "legacy-expired" }));
        Check("non-positive days threshold returns empty", StaleDevices.FindExpired(records, now, days: 0).Count == 0);

        // backward-compatible peers.json deserialization (missing LastSeenUtc field)
        string legacyJson = $"{{\"Id\":\"old-json\",\"Name\":\"Pixel\",\"Plat\":\"android\",\"PairedAt\":{Ms(now.AddDays(-15))}}}";
        var parsedLegacy = JsonSerializer.Deserialize<PeerRecord>(legacyJson)!;
        Check("legacy peers.json deserializes with null LastSeenUtc", parsedLegacy.LastSeenUtc is null);
        Check("legacy peers.json effective timestamp falls back to PairedAt",
              StaleDevices.EffectiveLastSeenUtc(parsedLegacy) == now.AddDays(-15));
        Check("legacy peers.json paired 15 days ago does not expire",
              StaleDevices.FindExpired(new[] { parsedLegacy }, now).Count == 0);

        Console.WriteLine($"{_passed} passed, {_failed} failed");
        return _failed == 0 ? 0 : 1;
    }
}
