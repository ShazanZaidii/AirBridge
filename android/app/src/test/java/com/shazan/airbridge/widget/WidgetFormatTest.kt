package com.shazan.airbridge.widget

import com.shazan.airbridge.phone.BluetoothBattery
import com.shazan.airbridge.phone.DeviceBattery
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

    @Test fun deltaAndSubtitleFormattingCoverCommonCases() {
        assertEquals("↓ 12%", WidgetFormat.formatDelta(-12))
        assertEquals("↑ 8%", WidgetFormat.formatDelta(8))
        assertEquals("0%", WidgetFormat.formatDelta(0))

        assertEquals("Today", WidgetFormat.formatDeviceSubtitle("Today", "All devices", emptyList()))
        assertEquals("Today · Pixel 9", WidgetFormat.formatDeviceSubtitle("Today", "All devices", listOf("Pixel 9")))
        assertEquals(
            "Today · Pixel 9 · MacBook",
            WidgetFormat.formatDeviceSubtitle("Today", "All devices", listOf("Pixel 9", "MacBook")),
        )
        assertEquals(
            "Today · All devices",
            WidgetFormat.formatDeviceSubtitle("Today", "All devices", listOf("Pixel 9", "MacBook", "ThinkPad")),
        )
    }

    @Test fun bluetoothAccessoryClassificationCoversClassesAndNameHints() {
        // Only AirPods use the stem-earbuds glyph (matching native macOS Batteries widget).
        assertEquals(
            "earbuds",
            BluetoothBattery.classifyKind(
                BluetoothBattery.MAJOR_AUDIO_VIDEO,
                BluetoothBattery.DEVICE_AUDIO_VIDEO_WEARABLE_HEADSET,
                "AirPods Pro",
            ),
        )
        assertEquals(
            "headphones",
            BluetoothBattery.classifyKind(
                BluetoothBattery.MAJOR_AUDIO_VIDEO,
                BluetoothBattery.DEVICE_AUDIO_VIDEO_WEARABLE_HEADSET,
                "realme Buds Wireless 3",
            ),
        )
        assertEquals(
            "headphones",
            BluetoothBattery.classifyKind(
                BluetoothBattery.MAJOR_AUDIO_VIDEO,
                BluetoothBattery.DEVICE_AUDIO_VIDEO_HEADPHONES,
                "Sony WF-1000XM5",
            ),
        )
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "Galaxy Buds2 Pro"))
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "Nothing Earbuds"))

        // Headphones by name hints and Bluetooth class.
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "WH-1000XM5"))
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "Bose QC Ultra"))
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "Beats Studio Pro"))
        assertEquals(
            "headphones",
            BluetoothBattery.classifyKind(
                BluetoothBattery.MAJOR_AUDIO_VIDEO,
                BluetoothBattery.DEVICE_AUDIO_VIDEO_HEADPHONES,
                "Studio Monitor",
            ),
        )
        assertEquals(
            "headphones",
            BluetoothBattery.classifyKind(BluetoothBattery.MAJOR_AUDIO_VIDEO, 0, "Unknown Audio"),
        )

        // Watch, speaker, keyboard, mouse, generic fallback.
        assertEquals("watch", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_WEARABLE_WRIST_WATCH, "Gear"))
        assertEquals("watch", BluetoothBattery.classifyKind(0, 0, "Mi Band 9"))
        assertEquals("speaker", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_AUDIO_VIDEO_LOUDSPEAKER, "JBL Flip"))
        assertEquals("speaker", BluetoothBattery.classifyKind(0, 0, "Home Speaker"))
        assertEquals("keyboard", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_PERIPHERAL_KEYBOARD, "K2"))
        assertEquals("keyboard", BluetoothBattery.classifyKind(0, 0, "Magic Keyboard"))
        assertEquals("mouse", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_PERIPHERAL_POINTING, "MX"))
        assertEquals("mouse", BluetoothBattery.classifyKind(0, 0, "Logitech Mouse"))
        assertEquals("accessory", BluetoothBattery.classifyKind(0, 0, "Tracker Tag"))
    }

    @Test fun extractBluetoothMacAndCanonicalAccessoryKeyNormalizeIdsAndNames() {
        assertEquals("98:47:44:ed:65:52", WidgetFormat.extractBluetoothMac("bt:98:47:44:ed:65:52"))
        assertEquals("98:47:44:ed:65:52", WidgetFormat.extractBluetoothMac("acc:mac1:bt:98:47:44:ed:65:52"))
        assertEquals("98:47:44:ed:65:52", WidgetFormat.extractBluetoothMac("acc:mac1:98-47-44-ED-65-52"))
        assertEquals("98:47:44:ed:65:52", WidgetFormat.extractBluetoothMac("98-47-44-ED-65-52"))
        assertNull(WidgetFormat.extractBluetoothMac("bt:my-headphones"))
        assertNull(WidgetFormat.extractBluetoothMac("acc:mac1:1234567890abcdef"))

        assertEquals(
            "realme buds wireless 3",
            WidgetFormat.canonicalAccessoryKey("  realme Buds\u200B Wireless-3! "),
        )
    }

    @Test fun deviceBatteryMessageIncludesOptionalAccessoriesOnlyWhenPresent() {
        val plain = DeviceBattery.message(DeviceBattery.Level(73, true))
        assertEquals("dev_battery", plain.getString("t"))
        assertEquals(73, plain.getInt("pct"))
        assertTrue(plain.getBoolean("charging"))
        assertFalse(plain.has("accessories"))

        val withAcc = DeviceBattery.message(
            DeviceBattery.Level(73, false),
            listOf(BluetoothBattery.Accessory("bt:aa:bb", "WH-1000XM5", "headphones", 60, false)),
        )
        val arr = withAcc.getJSONArray("accessories")
        assertEquals(1, arr.length())
        val item = arr.getJSONObject(0)
        assertEquals("bt:aa:bb", item.getString("id"))
        assertEquals("WH-1000XM5", item.getString("name"))
        assertEquals("headphones", item.getString("kind"))
        assertEquals(60, item.getInt("pct"))
        assertFalse(item.getBoolean("charging"))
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

    @Test fun parseDevBatteryAccessoriesValidatesAndNormalizesItems() {
        val msg = JSONObject(
            """
            {
              "t": "dev_battery",
              "pct": 85,
              "charging": false,
              "accessories": [
                {"id": "bt:1", "name": "AirPods Pro", "kind": "earbuds", "pct": 70, "charging": true},
                {"id": "bt:2", "name": "Mystery", "kind": "spaceship", "pct": 42},
                {"id": "bt:bad1", "name": "", "kind": "watch", "pct": 50},
                {"id": "bt:bad2", "name": "Broken", "kind": "watch", "pct": 140}
              ]
            }
            """.trimIndent(),
        )
        val parsed = WidgetFormat.parseDevBatteryAccessories(msg, peerId = "mac-1", nowMs = 5000L)
        assertEquals(2, parsed.size)
        assertEquals("acc:mac-1:bt:1", parsed[0].id)
        assertEquals("AirPods Pro", parsed[0].name)
        assertEquals("earbuds", parsed[0].kind)
        assertEquals(70, parsed[0].pct)
        assertTrue(parsed[0].charging)
        assertEquals("mac-1", parsed[0].hostPeerId)

        assertEquals("accessory", parsed[1].kind)
        assertEquals(42, parsed[1].pct)
        assertFalse(parsed[1].charging)

        assertTrue(WidgetFormat.parseDevBatteryAccessories(JSONObject("""{"t":"dev_battery","pct":50}"""), "mac-1", 5000L).isEmpty())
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

    @Test fun selectBatteryRowsDeduplicatesMultipointAccessoriesAndSupportsUpTo8() {
        val now = 200_000_000L
        val local = BatteryEntry("__local__", "Pixel 9", "android", 73, true, true, now, isLocal = true, kind = "phone")
        val localAccessories = listOf(
            BatteryEntry("bt:xm5", "WH-1000XM5", "accessory", 60, false, true, now, kind = "headphones"),
            BatteryEntry("bt:watch", "Pixel Watch", "accessory", 84, false, true, now, kind = "watch"),
        )
        val peers = listOf(
            BatteryEntry("mac", "MacBook Pro", "macos", 81, false, true, now - 1000L, kind = "laptop"),
            BatteryEntry("win", "Surface", "windows", 55, false, true, now - 2000L, kind = "laptop"),
            // Multipoint headphones also connected to the Mac (different case/spacing): must deduplicate!
            BatteryEntry("acc:mac:1", "  wh-1000xm5 ", "accessory", 58, false, true, now - 500L, kind = "headphones", hostPeerId = "mac"),
            BatteryEntry("acc:mac:2", "Magic Mouse", "accessory", 92, false, true, now - 500L, kind = "mouse", hostPeerId = "mac"),
            BatteryEntry("acc:mac:3", "Magic Keyboard", "accessory", 44, false, true, now - 500L, kind = "keyboard", hostPeerId = "mac"),
            // Disconnected peer's accessory must not appear.
            BatteryEntry("acc:off:1", "Ghost Buds", "accessory", 30, false, false, now - 500L, kind = "earbuds", hostPeerId = "off"),
            // Recently-seen offline peers fill remaining slots up to 8.
            BatteryEntry("ipad", "iPad", "ios", 49, false, false, now - 30_000L, kind = "phone"),
            BatteryEntry("linux", "ThinkPad", "linux", 20, false, false, now - 60_000L, kind = "laptop"),
        )

        val rows = WidgetFormat.selectBatteryRows(local, localAccessories, peers, nowMs = now, maxRows = 8)
        assertEquals(8, rows.size)
        assertEquals(
            listOf("__local__", "mac", "win", "bt:xm5", "bt:watch", "acc:mac:3", "acc:mac:2", "ipad"),
            rows.map { it.id },
        )
        // Multipoint headphone appeared only once and kept the live local reading (60%).
        assertEquals(1, rows.count { it.name.trim().equals("WH-1000XM5", ignoreCase = true) })
        assertEquals(60, rows.first { it.id == "bt:xm5" }.pct)
    }

    @Test fun selectBatteryRowsDeduplicatesMultipointByMacAltNamesAndAudioTokensWithoutFalseMerges() {
        val now = 300_000_000L
        val local = BatteryEntry("__local__", "V2404", "android", 36, true, true, now, isLocal = true, kind = "phone")

        // 1. Same Bluetooth MAC address with completely different custom nicknames on Android vs Mac.
        val macMatchRows = WidgetFormat.selectBatteryRows(
            local = local,
            localAccessories = listOf(
                BatteryEntry(
                    id = "bt:98:47:44:ed:65:52",
                    name = "My Gym Buds",
                    plat = "accessory",
                    pct = 60,
                    charging = false,
                    connected = true,
                    updatedAt = now,
                    kind = "headphones",
                ),
            ),
            peers = listOf(
                BatteryEntry("mac1", "MacBook Pro", "macos", 64, false, true, now, kind = "laptop"),
                BatteryEntry(
                    id = "acc:mac1:bt:98:47:44:ed:65:52",
                    name = "realme Buds Wireless 3",
                    plat = "accessory",
                    pct = 60,
                    charging = false,
                    connected = true,
                    updatedAt = now,
                    kind = "headphones",
                    hostPeerId = "mac1",
                ),
            ),
            nowMs = now,
        )
        assertEquals(listOf("__local__", "mac1", "bt:98:47:44:ed:65:52"), macMatchRows.map { it.id })

        // 2. Different alias vs hardware name matched through altNames (no MAC in peer ID).
        val altNameRows = WidgetFormat.selectBatteryRows(
            local = local,
            localAccessories = listOf(
                BatteryEntry(
                    id = "bt:alias-only",
                    name = "Shazan's Buds",
                    plat = "accessory",
                    pct = 60,
                    charging = false,
                    connected = true,
                    updatedAt = now,
                    kind = "headphones",
                    altNames = setOf("Shazan's Buds", "realme Buds Wireless 3"),
                ),
            ),
            peers = listOf(
                BatteryEntry("mac1", "MacBook Pro", "macos", 64, false, true, now, kind = "laptop"),
                BatteryEntry(
                    id = "acc:mac1:realme-buds-wireless-3",
                    name = "realme Buds Wireless 3",
                    plat = "accessory",
                    pct = 60,
                    charging = false,
                    connected = true,
                    updatedAt = now,
                    kind = "headphones",
                    hostPeerId = "mac1",
                ),
            ),
            nowMs = now,
        )
        assertEquals(listOf("__local__", "mac1", "bt:alias-only"), altNameRows.map { it.id })

        // 3. Two genuinely different headphones at the exact same 60% MUST NOT collapse, and AirPods Case stays separate.
        val distinctRows = WidgetFormat.selectBatteryRows(
            local = local,
            localAccessories = listOf(
                BatteryEntry("bt:11:22:33:44:55:66", "Sony WH-1000XM5", "accessory", 60, false, true, now, kind = "headphones"),
                BatteryEntry("bt:aa:bb:cc:dd:ee:ff", "AirPods Pro", "accessory", 60, false, true, now, kind = "earbuds"),
            ),
            peers = listOf(
                BatteryEntry("acc:mac1:aa-bb-cc-dd-ee-ff:case", "AirPods Pro Case", "accessory", 80, false, true, now, kind = "earbuds", hostPeerId = "mac1"),
                BatteryEntry("acc:mac1:other", "Galaxy Buds Pro", "accessory", 60, false, true, now, kind = "headphones", hostPeerId = "mac1"),
                BatteryEntry("acc:mac1:other2", "Nothing Buds Pro", "accessory", 60, false, true, now, kind = "headphones", hostPeerId = "mac1"),
            ),
            nowMs = now,
        )
        assertEquals(6, distinctRows.size)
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

    @Test fun combineScreenTimeMergesDevicesAppsAndComputesSevenDayAverageDelta() {
        val localDays = listOf(
            ScreenTimeDay("2026-12-23", 7200L),
            ScreenTimeDay("2026-12-24", 10800L),
            ScreenTimeDay(
                day = "2026-12-25",
                seconds = 5400L,
                hours = List(24) { if (it == 9) 1800L else if (it == 10) 3600L else 0L },
                apps = listOf(
                    ScreenTimeApp("com.android.chrome", "Chrome", 2400L),
                    ScreenTimeApp("com.whatsapp", "WhatsApp", 2000L),
                    ScreenTimeApp("com.spotify.music", "Spotify", 1000L),
                ),
            ),
        )
        val macSnapshot = PeerScreenTimeSnapshot(
            peerId = "mac-1",
            peerName = "MacBook Pro",
            peerPlat = "macos",
            updatedAt = 1000L,
            days = listOf(
                ScreenTimeDay("2026-12-23", 10800L), // combined 12-23 = 18000s (5h)
                ScreenTimeDay("2026-12-24", 10800L), // combined 12-24 = 21600s (6h) -> prior avg = 19800s
                ScreenTimeDay(
                    day = "2026-12-25",
                    seconds = 10800L, // combined today = 16200s -> vs 19800s avg = -18%
                    hours = List(24) { if (it == 10) 3600L else if (it == 11) 7200L else 0L },
                    apps = listOf(
                        ScreenTimeApp("com.google.Chrome", "chrome", 5400L), // merges with Android Chrome -> 7800s
                        ScreenTimeApp("com.microsoft.VSCode", "VS Code", 3600L),
                        ScreenTimeApp("com.whatsapp", "WhatsApp Desktop", 1800L), // merges by id -> 3800s
                    ),
                ),
            ),
        )

        val combined = WidgetFormat.combineScreenTime(
            localName = "Pixel 9",
            localDays = localDays,
            peerSnapshots = listOf(macSnapshot),
            todayKey = "2026-12-25",
            maxApps = 3,
        )

        assertEquals(16200L, combined.todaySeconds)
        assertEquals(19800L, combined.averageSeconds)
        assertEquals(-18, combined.deltaPercent)
        assertEquals(2, combined.deviceCount)
        assertEquals(listOf("Pixel 9", "MacBook Pro"), combined.deviceNames)
        assertEquals(
            listOf("2026-12-23" to 18000L, "2026-12-24" to 21600L, "2026-12-25" to 16200L),
            combined.dailySeconds,
        )
        // Hourly sums across devices for today.
        assertEquals(1800L, combined.hourlySeconds[9])
        assertEquals(7200L, combined.hourlySeconds[10])
        assertEquals(7200L, combined.hourlySeconds[11])
        // Top 3 merged apps: Chrome (7800), WhatsApp (3800), VS Code (3600).
        assertEquals(listOf("Chrome", "WhatsApp", "VS Code"), combined.topApps.map { it.name })
        assertEquals(listOf(7800L, 3800L, 3600L), combined.topApps.map { it.seconds })
        // Per-device today totals sorted descending by today's seconds.
        assertEquals(listOf("MacBook Pro" to 10800L, "Pixel 9" to 5400L), combined.deviceTotals)
    }

    @Test fun computeScreenTimeLayoutNeverClipsAcrossWidgetHeights() {
        assertEquals(3, WidgetFormat.MAX_APP_ROWS)

        val heights = listOf(100f, 115f, 130f, 145f, 165f, 200f, 220f, 260f, 300f)
        var prevRows = 0
        for (h in heights) {
            val layout = WidgetFormat.computeScreenTimeLayout(
                widthDp = 320f,
                heightDp = h,
                appCount = 5,
                deviceTotalsCount = 2,
            )
            assertTrue("divider above bottom at h=$h", layout.dividerY < h)
            assertTrue(
                "last row must never clip at h=$h (bottom=${layout.lastRowBottomDp}, max=${h - layout.lowerPadBottom})",
                layout.lastRowBottomDp <= h - layout.lowerPadBottom + 0.01f,
            )
            assertTrue(
                "content must never clip at h=$h (bottom=${layout.contentBottomDp}, max=${h - layout.lowerPadBottom})",
                layout.contentBottomDp <= h - layout.lowerPadBottom + 0.01f,
            )
            assertTrue("visibleRows should grow monotonically (h=$h)", layout.visibleRows >= prevRows)
            prevRows = layout.visibleRows
        }

        // Spot-check key height breakpoints.
        val h100 = WidgetFormat.computeScreenTimeLayout(320f, 100f, appCount = 5, deviceTotalsCount = 2)
        assertFalse(h100.showWeekdayLabels)
        assertFalse(h100.showDeviceFooter)
        assertEquals(1, h100.visibleRows)

        val h130 = WidgetFormat.computeScreenTimeLayout(320f, 130f, appCount = 5, deviceTotalsCount = 2)
        assertTrue(h130.showWeekdayLabels)
        assertEquals(1, h130.visibleRows)

        val h165 = WidgetFormat.computeScreenTimeLayout(320f, 165f, appCount = 5, deviceTotalsCount = 2)
        assertEquals(2, h165.visibleRows)

        val h200 = WidgetFormat.computeScreenTimeLayout(320f, 200f, appCount = 5, deviceTotalsCount = 2)
        assertEquals(3, h200.visibleRows)
        assertFalse(h200.showDeviceFooter)

        val h260Multi = WidgetFormat.computeScreenTimeLayout(320f, 260f, appCount = 5, deviceTotalsCount = 2)
        assertTrue(h260Multi.showDeviceFooter)
        assertEquals(4, h260Multi.visibleRows)
        assertTrue(h260Multi.lastRowBottomDp < h260Multi.footerY)

        val h260Single = WidgetFormat.computeScreenTimeLayout(320f, 260f, appCount = 5, deviceTotalsCount = 1)
        assertFalse(h260Single.showDeviceFooter)
        assertEquals(5, h260Single.visibleRows)
    }

    @Test fun combineScreenTimeSupportsHourlyFallbackAndPeerOnlyWithoutLocalPermission() {
        val peerOnly = PeerScreenTimeSnapshot(
            peerId = "mac-1",
            peerName = "MacBook Pro",
            peerPlat = "macos",
            updatedAt = 2000L,
            days = listOf(
                ScreenTimeDay(
                    day = "2026-12-25",
                    seconds = 3600L,
                    hours = List(24) { if (it == 14) 3600L else 0L },
                    apps = listOf(ScreenTimeApp("com.apple.Safari", "Safari", 3600L)),
                ),
            ),
        )
        val combined = WidgetFormat.combineScreenTime(
            localName = "Pixel 9",
            localDays = emptyList(),
            peerSnapshots = listOf(peerOnly),
            todayKey = "2026-12-25",
            maxApps = 3,
        )
        assertEquals(3600L, combined.todaySeconds)
        assertNull(combined.averageSeconds)
        assertNull(combined.deltaPercent)
        assertEquals(1, combined.dailySeconds.size)
        assertEquals(3600L, combined.hourlySeconds[14])
        assertEquals(listOf("MacBook Pro"), combined.deviceNames)
        assertEquals(listOf("Safari"), combined.topApps.map { it.name })
    }

    @Test fun parseAndSerializePeerScreenTimeRoundTripsCleanly() {
        val msg = JSONObject(
            """
            {
              "t": "screen_time",
              "days": [
                {
                  "day": "2026-12-24",
                  "s": 4200
                },
                {
                  "day": "2026-12-25",
                  "s": 5400,
                  "hours": [0,0,0,0,0,0,0,0,0,1800,3600,0,0,0,0,0,0,0,0,0,0,0,0,0],
                  "apps": [
                    {"id": "com.apple.Safari", "name": "Safari", "s": 3600},
                    {"id": "com.apple.Notes", "name": "Notes", "s": 1800}
                  ]
                }
              ]
            }
            """.trimIndent(),
        )
        val days = WidgetFormat.parseScreenTimeDays(msg)
        assertEquals(2, days.size)
        assertEquals(5400L, days[1].seconds)
        assertEquals(24, days[1].hours?.size)
        assertEquals(2, days[1].apps.size)

        val snap = PeerScreenTimeSnapshot("mac-1", "MacBook Pro", "macos", 12345L, days)
        val json = WidgetFormat.serializePeerScreenTime(listOf(snap))
        val restored = WidgetFormat.deserializePeerScreenTime(json)
        assertEquals(1, restored.size)
        assertEquals(snap, restored["mac-1"])
        assertTrue(WidgetFormat.deserializePeerScreenTime("bad-json").isEmpty())
    }

    @Test fun peerBatterySerializationRoundTripsAndIgnoresMalformedJson() {
        val entries = listOf(
            BatteryEntry("p1", "MacBook", "macos", 82, true, true, 123456L, kind = "laptop"),
            BatteryEntry("p2", "ThinkPad", "windows", 41, false, false, 123000L, kind = "laptop"),
            BatteryEntry("acc:p1:bt1", "AirPods Pro", "accessory", 65, false, true, 123456L, kind = "earbuds", hostPeerId = "p1"),
        )
        val json = WidgetFormat.serializePeers(entries)
        val restored = WidgetFormat.deserializePeers(json)
        assertEquals(3, restored.size)
        assertEquals(entries[0], restored["p1"])
        assertEquals(entries[1], restored["p2"])
        assertEquals(entries[2], restored["acc:p1:bt1"])
        assertTrue(WidgetFormat.deserializePeers("not-json").isEmpty())
        assertTrue(WidgetFormat.deserializePeers("""[{"id":"","pct":50},{"id":"bad","pct":150}]""").isEmpty())
    }
}
