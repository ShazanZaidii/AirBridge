package com.shazan.airbridge.widget

import com.shazan.airbridge.phone.screentime.ScreenTimeCompute
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WidgetFormatTest {
    @Test fun durationFormattingCoversZeroSubMinuteMinutesAndHours() {
        assertEquals("0m", WidgetFormat.formatDuration(-5))
        assertEquals("0m", WidgetFormat.formatDuration(0))
        assertEquals("< 1m", WidgetFormat.formatDuration(1))
        assertEquals("< 1m", WidgetFormat.formatDuration(59))
        assertEquals("1m", WidgetFormat.formatDuration(60))
        assertEquals("45m", WidgetFormat.formatDuration(45 * 60 + 30))
        assertEquals("1h", WidgetFormat.formatDuration(3600))
        assertEquals("2h", WidgetFormat.formatDuration(7200))
        assertEquals("2h 14m", WidgetFormat.formatDuration(2 * 3600 + 14 * 60 + 50))
    }

    @Test fun batteryFormattingClampsPercentAndIncludesChargingLabel() {
        assertEquals("0%", WidgetFormat.formatPercent(-10))
        assertEquals("87%", WidgetFormat.formatPercent(87))
        assertEquals("100%", WidgetFormat.formatPercent(140))
        assertEquals("87% · Charging", WidgetFormat.formatBatteryStatus(87, true, "Charging"))
        assertEquals("87%", WidgetFormat.formatBatteryStatus(87, false, "Charging"))
    }

    @Test fun parseDevBatteryValidatesPayload() {
        assertEquals(87 to true, WidgetFormat.parseDevBattery(JSONObject("""{"t":"dev_battery","pct":87,"charging":true}""")))
        assertEquals(0 to false, WidgetFormat.parseDevBattery(JSONObject("""{"t":"dev_battery","pct":0}""")))
        assertEquals(100 to false, WidgetFormat.parseDevBattery(JSONObject("""{"t":"dev_battery","pct":100,"charging":false}""")))
        assertNull(WidgetFormat.parseDevBattery(JSONObject("""{"t":"dev_battery"}""")))
        assertNull(WidgetFormat.parseDevBattery(JSONObject("""{"t":"dev_battery","pct":-1}""")))
        assertNull(WidgetFormat.parseDevBattery(JSONObject("""{"t":"dev_battery","pct":101}""")))
        assertNull(WidgetFormat.parseDevBattery(JSONObject("""{"t":"dev_battery","pct":"87"}""")))
    }

    @Test fun selectBatteryRowsPutsLocalFirstThenConnectedThenRecentWithinTtl() {
        val now = 100_000_000L
        val local = BatteryEntry("__local__", "Pixel 9", "android", 64, false, true, now, isLocal = true)
        val peers = listOf(
            BatteryEntry("old", "Old Mac", "macos", 40, false, false, now - WidgetFormat.RECENT_PEER_TTL_MS - 1),
            BatteryEntry("recent", "iPad", "ios", 52, false, false, now - 60_000L),
            BatteryEntry("conn_older", "ThinkPad", "linux", 78, true, true, now - 5_000L),
            BatteryEntry("conn_newer", "MacBook Pro", "macos", 91, false, true, now - 1_000L),
            BatteryEntry("recent_older", "Surface", "windows", 33, false, false, now - 120_000L),
        )
        val rows = WidgetFormat.selectBatteryRows(local, peers, nowMs = now, maxRows = 4)
        assertEquals(listOf("__local__", "conn_newer", "conn_older", "recent"), rows.map { it.id })
        assertTrue(rows[0].isLocal)
        assertTrue(rows[1].connected)
        assertFalse(rows[3].connected)
    }

    @Test fun screenTimeSummarySortsTopAppsAndComputesProportionalBars() {
        val day = ScreenTimeCompute.DayOut(
            day = "2026-12-25",
            seconds = 7200L, // 2h
            hours = null,
            apps = listOf(
                ScreenTimeCompute.AppOut("a", "Notes", 600L),
                ScreenTimeCompute.AppOut("b", "Browser", 3600L),
                ScreenTimeCompute.AppOut("c", "ZeroApp", 0L),
                ScreenTimeCompute.AppOut("d", "Chat", 1800L),
                ScreenTimeCompute.AppOut("e", "Mail", 1200L),
            ),
        )
        val summary = WidgetFormat.buildScreenTimeSummary(day, maxApps = 3)
        assertEquals(7200L, summary.totalSeconds)
        assertEquals(listOf("Browser", "Chat", "Mail"), summary.topApps.map { it.name })
        assertEquals(listOf(50, 25, 16), summary.topApps.map { it.barPercent })
    }

    @Test fun screenTimeSummaryHandlesNullOrEmptyDay() {
        val empty = WidgetFormat.buildScreenTimeSummary(null)
        assertEquals(0L, empty.totalSeconds)
        assertTrue(empty.topApps.isEmpty())
    }

    @Test fun peerBatterySerializationRoundTripsAndIgnoresMalformedJson() {
        val entries = listOf(
            BatteryEntry("p1", "MacBook", "macos", 82, true, true, 123456L),
            BatteryEntry("p2", "ThinkPad", "windows", 41, false, false, 123000L),
        )
        val json = WidgetFormat.serializePeers(entries)
        val restored = WidgetFormat.deserializePeers(json)
        assertEquals(2, restored.size)
        assertEquals(entries[0], restored["p1"])
        assertEquals(entries[1], restored["p2"])
        assertTrue(WidgetFormat.deserializePeers("not-json").isEmpty())
        assertTrue(WidgetFormat.deserializePeers("""[{"id":"","pct":50},{"id":"bad","pct":150}]""").isEmpty())
    }
}
