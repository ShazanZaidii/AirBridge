package com.shazan.airbridge.widget

import com.shazan.airbridge.phone.screentime.ScreenTimeCompute
import org.json.JSONArray
import org.json.JSONObject
import java.time.LocalDate
import java.util.TreeMap

/** One device or accessory shown in the Batteries home-screen widget. */
data class BatteryEntry(
    val id: String,
    val name: String,
    val plat: String,
    val pct: Int,
    val charging: Boolean,
    val connected: Boolean,
    val updatedAt: Long,
    val isLocal: Boolean = false,
    val kind: String = "",
    val hostPeerId: String? = null,
    val altNames: Set<String> = emptySet(),
) {
    /** Resolved icon kind ("laptop", "phone", "headphones", "earbuds", "watch", "speaker", "keyboard", "mouse", "accessory"). */
    fun resolvedKind(): String = kind.ifBlank { WidgetFormat.defaultKindForPlatform(plat) }
}

/** One app row shown in the Screen Time home-screen widget. */
data class AppUsageRow(
    val id: String,
    val name: String,
    val seconds: Long,
    val barPercent: Int,
)

/** Today's single-device summary (legacy helper kept for direct testing). */
data class ScreenTimeSummary(
    val totalSeconds: Long,
    val topApps: List<AppUsageRow>,
)

/** One app's usage inside a [ScreenTimeDay]. */
data class ScreenTimeApp(
    val id: String,
    val name: String,
    val seconds: Long,
)

/** One day's screen time for a single device (local phone or a paired peer). */
data class ScreenTimeDay(
    val day: String,
    val seconds: Long,
    val hours: List<Long>? = null,
    val apps: List<ScreenTimeApp> = emptyList(),
)

/** Cached screen time snapshot for one paired peer. */
data class PeerScreenTimeSnapshot(
    val peerId: String,
    val peerName: String,
    val peerPlat: String,
    val updatedAt: Long,
    val days: List<ScreenTimeDay>,
)

/** Cross-device combined Screen Time summary rendered by the home-screen widget. */
data class CombinedScreenTimeSummary(
    val todaySeconds: Long,
    val dailySeconds: List<Pair<String, Long>>,
    val hourlySeconds: List<Long>,
    val averageSeconds: Long?,
    val deltaPercent: Int?,
    val topApps: List<AppUsageRow>,
    val deviceCount: Int,
    val deviceNames: List<String>,
    val deviceTotals: List<Pair<String, Long>> = emptyList(),
)

/** Pure dp-space layout budget for the Screen Time widget, guaranteeing zero clipping across all heights. */
data class ScreenTimeLayout(
    val widthDp: Float,
    val heightDp: Float,
    val padX: Float,
    val topPad: Float,
    val headlineSp: Float,
    val subtitleSp: Float,
    val headerH: Float,
    val chartTop: Float,
    val chartH: Float,
    val showWeekdayLabels: Boolean,
    val dividerY: Float,
    val lowerPadTop: Float,
    val lowerPadBottom: Float,
    val rowStartY: Float,
    val rowH: Float,
    val rowGap: Float,
    val badgeSize: Float,
    val visibleRows: Int,
    val showDeviceFooter: Boolean,
    val footerY: Float,
    val footerH: Float,
) {
    /** Bottom edge (in dp) of the last rendered app row, or [dividerY] if no rows are shown. */
    val lastRowBottomDp: Float
        get() = if (visibleRows <= 0) dividerY else rowStartY + visibleRows * rowH + (visibleRows - 1) * rowGap

    /** Bottom edge (in dp) of the lowest rendered content inside the lower band. */
    val contentBottomDp: Float
        get() = if (showDeviceFooter) maxOf(lastRowBottomDp, footerY + footerH) else lastRowBottomDp
}

/**
 * Pure formatting, sorting, filtering, merging and persistence helpers for the home-screen widgets.
 * Kept free of Android framework types so [WidgetFormatTest] verifies it directly on the JVM.
 */
object WidgetFormat {
    const val MAX_BATTERY_ROWS = 8
    const val MAX_APP_ROWS = 5
    const val MAX_SCREEN_TIME_DAYS = 7
    /** Keep recently-seen paired devices visible for up to 24 hours after disconnect. */
    const val RECENT_PEER_TTL_MS = 24L * 60 * 60 * 1000

    private const val MAX_DAY_SECONDS = 86_400L
    private const val MAX_HOUR_SECONDS = 3_600L

    private val VALID_ACCESSORY_KINDS = setOf(
        "headphones", "earbuds", "watch", "speaker", "keyboard", "mouse", "accessory",
    )

    private val AUDIO_ACCESSORY_KINDS = setOf("headphones", "earbuds")

    private val GENERIC_AUDIO_TOKENS = setOf(
        "buds", "earbuds", "headphones", "headset", "wireless", "bluetooth", "audio",
        "pro", "air", "max", "mini", "plus", "ultra", "lite", "le", "stereo", "hands", "free",
    )

    private val DAY_KEY_REGEX = Regex("^\\d{4}-\\d{2}-\\d{2}$")
    private val MAC_EXTRACT_REGEX = Regex("(?i)(?:^|[^0-9a-f])([0-9a-f]{2}(?:[:-][0-9a-f]{2}){5})(?:$|[^0-9a-f])")
    private val INVISIBLE_CHARS_REGEX = Regex("[\\p{Cc}\\p{Cf}]")
    private val NON_ALNUM_REGEX = Regex("[^\\p{L}\\p{Nd}]+")

    fun clampPercent(pct: Int): Int = pct.coerceIn(0, 100)

    fun formatPercent(pct: Int): String = "${clampPercent(pct)}%"

    /** Maps a protocol platform string (`android`, `ios`, `macos`, `windows`, `linux`) to a default icon kind. */
    fun defaultKindForPlatform(plat: String): String = when (plat.lowercase()) {
        "android", "ios" -> "phone"
        "macos", "windows", "linux" -> "laptop"
        else -> "accessory"
    }

    fun normalizeName(name: String): String =
        name.trim().lowercase().replace(Regex("\\s+"), " ")

    /**
     * Extracts a canonical lowercase colon-separated Bluetooth MAC (`xx:xx:xx:xx:xx:xx`) from
     * accessory IDs such as `"bt:98:47:44:ed:65:52"`, `"acc:mac1:bt:98:47:44:ed:65:52"`, or
     * `"98-47-44-ED-65-52"`. Returns null if no 6-byte MAC address is present.
     */
    fun extractBluetoothMac(id: String): String? {
        val m = MAC_EXTRACT_REGEX.find(id) ?: return null
        return m.groupValues[1].replace('-', ':').lowercase()
    }

    /**
     * Strips invisible/control characters, lowercases, replaces punctuation with spaces, and
     * collapses whitespace so multipoint Bluetooth names compare identically across OSes.
     */
    fun canonicalAccessoryKey(name: String): String {
        val cleaned = INVISIBLE_CHARS_REGEX.replace(name, "")
        return NON_ALNUM_REGEX.replace(cleaned.lowercase(), " ").trim()
    }

    private fun isCaseAccessory(entry: BatteryEntry): Boolean {
        if (entry.id.lowercase().endsWith(":case")) return true
        val tokens = canonicalAccessoryKey(entry.name).split(' ')
        return "case" in tokens
    }

    private fun canonicalNamesOf(entry: BatteryEntry): Set<String> {
        val out = LinkedHashSet<String>()
        canonicalAccessoryKey(entry.name).takeIf { it.isNotEmpty() }?.let { out.add(it) }
        for (alt in entry.altNames) {
            canonicalAccessoryKey(alt).takeIf { it.isNotEmpty() }?.let { out.add(it) }
        }
        return out
    }

    /** Returns true when two Bluetooth accessory entries refer to the same physical accessory. */
    internal fun isSameAccessory(a: BatteryEntry, b: BatteryEntry): Boolean {
        if (isCaseAccessory(a) != isCaseAccessory(b)) return false

        val macA = extractBluetoothMac(a.id)
        val macB = extractBluetoothMac(b.id)
        if (macA != null && macB != null && macA == macB) return true

        val namesA = canonicalNamesOf(a)
        val namesB = canonicalNamesOf(b)
        if (namesA.isEmpty() || namesB.isEmpty()) {
            return a.id.equals(b.id, ignoreCase = true)
        }
        if (namesA.any { it in namesB }) return true

        if (a.resolvedKind() in AUDIO_ACCESSORY_KINDS && b.resolvedKind() in AUDIO_ACCESSORY_KINDS) {
            for (ka in namesA) {
                for (kb in namesB) {
                    if (ka.length >= 4 && kb.length >= 4 && (ka.contains(kb) || kb.contains(ka))) {
                        return true
                    }
                    val tokensA = ka.split(' ').filter { it.isNotEmpty() }.toSet()
                    val tokensB = kb.split(' ').filter { it.isNotEmpty() }.toSet()
                    val shared = tokensA.intersect(tokensB)
                    if (shared.size >= 2) {
                        val hasDistinctiveToken = shared.any { it !in GENERIC_AUDIO_TOKENS }
                        val minSize = minOf(tokensA.size, tokensB.size).coerceAtLeast(1)
                        if (hasDistinctiveToken && shared.size.toFloat() / minSize >= 0.6f) {
                            return true
                        }
                    }
                }
            }
        }
        return false
    }

    /** Compact status text (e.g. "87% · Charging" or "87%"), suitable for labels and content descriptions. */
    fun formatBatteryStatus(pct: Int, charging: Boolean, chargingLabel: String): String {
        val base = formatPercent(pct)
        return if (charging && chargingLabel.isNotBlank()) "$base · $chargingLabel" else base
    }

    /** Formats a screen-time duration in seconds into a compact human string ("0m", "< 1m", "45m", "2h", "2h 14m"). */
    fun formatDuration(seconds: Long): String {
        if (seconds <= 0L) return "0m"
        if (seconds < 60L) return "< 1m"
        val totalMinutes = seconds / 60L
        val hours = totalMinutes / 60L
        val mins = totalMinutes % 60L
        return when {
            hours == 0L -> "${mins}m"
            mins == 0L -> "${hours}h"
            else -> "${hours}h ${mins}m"
        }
    }

    /** Formats a vs-average percentage delta ("↓ 12%", "↑ 8%", "0%"). */
    fun formatDelta(deltaPercent: Int): String = when {
        deltaPercent < 0 -> "↓ ${-deltaPercent}%"
        deltaPercent > 0 -> "↑ $deltaPercent%"
        else -> "0%"
    }

    /** Builds the compact subtitle under the Screen Time headline (e.g. "Today · All devices"). */
    fun formatDeviceSubtitle(
        todayLabel: String,
        allDevicesLabel: String,
        deviceNames: List<String>,
    ): String = when {
        deviceNames.isEmpty() -> todayLabel
        deviceNames.size == 1 -> "$todayLabel · ${deviceNames[0]}"
        deviceNames.size == 2 -> {
            val joined = "$todayLabel · ${deviceNames[0]} · ${deviceNames[1]}"
            if (joined.length <= 32) joined else "$todayLabel · $allDevicesLabel"
        }
        else -> "$todayLabel · $allDevicesLabel"
    }

    /** Parses an incoming `dev_battery` JSON payload (§14). Returns (pct, charging) or null if invalid. */
    fun parseDevBattery(json: JSONObject): Pair<Int, Boolean>? {
        if (!json.has("pct") || json.isNull("pct")) return null
        val raw = json.opt("pct")
        val pct = when (raw) {
            is Number -> raw.toInt()
            else -> return null
        }
        if (pct !in 0..100) return null
        val charging = json.optBoolean("charging", false)
        return pct to charging
    }

    /**
     * Parses the optional `accessories` array inside an incoming `dev_battery` payload (§14).
     * Invalid entries are skipped gracefully so older/partial peers never break parsing.
     */
    fun parseDevBatteryAccessories(
        json: JSONObject,
        peerId: String,
        nowMs: Long,
    ): List<BatteryEntry> {
        val arr = json.optJSONArray("accessories") ?: return emptyList()
        val out = ArrayList<BatteryEntry>(arr.length())
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            if (!o.has("pct") || o.isNull("pct")) continue
            val rawPct = o.opt("pct")
            val pct = (rawPct as? Number)?.toInt() ?: continue
            if (pct !in 0..100) continue
            val name = o.optString("name").trim().takeIf { it.isNotBlank() } ?: continue
            val rawId = o.optString("id").trim().ifBlank { normalizeName(name) }
            val rawKind = o.optString("kind").trim().lowercase()
            val kind = when {
                rawKind == "earbuds" && "airpods" !in name.lowercase() -> "headphones"
                rawKind in VALID_ACCESSORY_KINDS -> rawKind
                else -> "accessory"
            }
            val charging = o.optBoolean("charging", false)
            out.add(
                BatteryEntry(
                    id = "acc:$peerId:$rawId",
                    name = name,
                    plat = "accessory",
                    pct = pct,
                    charging = charging,
                    connected = true,
                    updatedAt = nowMs,
                    isLocal = false,
                    kind = kind,
                    hostPeerId = peerId,
                ),
            )
        }
        return out
    }

    /**
     * Builds the ordered list of entries for the Batteries widget (up to [maxRows], default 8):
     * 1. [local] (this phone)
     * 2. Connected paired peers (computers/phones, newest first)
     * 3. Connected Bluetooth accessories ([localAccessories] + accessories from connected peers),
     *    deduplicated by normalized lowercase name so multipoint headsets appear once
     * 4. Recently-seen offline paired peers within [ttlMs]
     */
    fun selectBatteryRows(
        local: BatteryEntry?,
        localAccessories: List<BatteryEntry>,
        peers: List<BatteryEntry>,
        nowMs: Long,
        maxRows: Int = MAX_BATTERY_ROWS,
        ttlMs: Long = RECENT_PEER_TTL_MS,
    ): List<BatteryEntry> {
        if (maxRows <= 0) return emptyList()

        val peerDevices = peers.filter { it.hostPeerId == null }
        val connectedPeers = peerDevices
            .filter { it.connected }
            .sortedWith(
                compareByDescending<BatteryEntry> { it.updatedAt }
                    .thenBy { it.name.lowercase() }
                    .thenBy { it.id },
            )
        val offlinePeers = peerDevices
            .filter { !it.connected && (nowMs - it.updatedAt) <= ttlMs }
            .sortedWith(
                compareByDescending<BatteryEntry> { it.updatedAt }
                    .thenBy { it.name.lowercase() }
                    .thenBy { it.id },
            )

        val peerAccessories = peers
            .filter { it.hostPeerId != null && it.connected }
            .sortedWith(
                compareByDescending<BatteryEntry> { it.updatedAt }
                    .thenBy { it.name.lowercase() }
                    .thenBy { it.id },
            )

        val mergedAccessories = ArrayList<BatteryEntry>()
        fun tryAddAccessory(raw: BatteryEntry) {
            val normalized = raw.copy(
                pct = clampPercent(raw.pct),
                connected = true,
                isLocal = false,
                kind = raw.resolvedKind(),
            )
            if (mergedAccessories.none { existing -> isSameAccessory(existing, normalized) }) {
                mergedAccessories.add(normalized)
            }
        }
        for (a in localAccessories) tryAddAccessory(a)
        for (a in peerAccessories) tryAddAccessory(a)

        val out = ArrayList<BatteryEntry>(maxRows)
        if (local != null) {
            out.add(
                local.copy(
                    pct = clampPercent(local.pct),
                    isLocal = true,
                    connected = true,
                    kind = local.resolvedKind(),
                ),
            )
        }
        for (p in connectedPeers) {
            if (out.size >= maxRows) break
            out.add(p.copy(pct = clampPercent(p.pct), isLocal = false, kind = p.resolvedKind()))
        }
        for (a in mergedAccessories) {
            if (out.size >= maxRows) break
            out.add(a)
        }
        for (p in offlinePeers) {
            if (out.size >= maxRows) break
            out.add(p.copy(pct = clampPercent(p.pct), isLocal = false, kind = p.resolvedKind()))
        }
        return out
    }

    /** Convenience overload without local accessories. */
    fun selectBatteryRows(
        local: BatteryEntry?,
        peers: List<BatteryEntry>,
        nowMs: Long,
        maxRows: Int = MAX_BATTERY_ROWS,
        ttlMs: Long = RECENT_PEER_TTL_MS,
    ): List<BatteryEntry> = selectBatteryRows(local, emptyList(), peers, nowMs, maxRows, ttlMs)

    /** Builds the single-device Screen Time widget summary (today's total + top apps with proportional 0..100 bars). */
    fun buildScreenTimeSummary(
        day: ScreenTimeCompute.DayOut?,
        maxApps: Int = MAX_APP_ROWS,
    ): ScreenTimeSummary {
        if (day == null || maxApps <= 0) return ScreenTimeSummary(day?.seconds?.coerceAtLeast(0L) ?: 0L, emptyList())
        val total = day.seconds.coerceAtLeast(0L)
        val top = day.apps.orEmpty()
            .filter { it.seconds > 0L }
            .sortedWith(compareByDescending<ScreenTimeCompute.AppOut> { it.seconds }.thenBy { it.name.lowercase() })
            .take(maxApps)
        val maxAppSec = top.maxOfOrNull { it.seconds } ?: 0L
        val denom = maxOf(total, maxAppSec, 1L)
        val rows = top.map { app ->
            val pct = ((app.seconds * 100L) / denom).toInt().coerceIn(2, 100)
            AppUsageRow(
                id = app.id,
                name = app.name.ifBlank { app.id },
                seconds = app.seconds,
                barPercent = pct,
            )
        }
        return ScreenTimeSummary(totalSeconds = total, topApps = rows)
    }

    /** Converts [ScreenTimeCompute.DayOut] from this phone into a [ScreenTimeDay]. */
    fun fromDayOut(day: ScreenTimeCompute.DayOut): ScreenTimeDay = ScreenTimeDay(
        day = day.day,
        seconds = day.seconds.coerceIn(0L, MAX_DAY_SECONDS),
        hours = day.hours?.takeIf { it.size == 24 }?.map { it.coerceIn(0L, MAX_HOUR_SECONDS) },
        apps = day.apps.orEmpty()
            .filter { it.seconds > 0L }
            .map { ScreenTimeApp(it.id, it.name.ifBlank { it.id }, it.seconds.coerceIn(0L, MAX_DAY_SECONDS)) },
    )

    /** Parses the `days` array of an incoming §15 `screen_time` JSON payload. */
    fun parseScreenTimeDays(msg: JSONObject, maxDays: Int = MAX_SCREEN_TIME_DAYS): List<ScreenTimeDay> {
        val arr = msg.optJSONArray("days") ?: return emptyList()
        val byDay = TreeMap<String, ScreenTimeDay>()
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val day = o.optString("day").trim()
            if (!DAY_KEY_REGEX.matches(day)) continue
            if (!o.has("s") || o.isNull("s")) continue
            val rawS = o.opt("s")
            val seconds = (rawS as? Number)?.toLong()?.coerceIn(0L, MAX_DAY_SECONDS) ?: continue

            val hoursArr = o.optJSONArray("hours")
            val hours = if (hoursArr != null && hoursArr.length() == 24) {
                List(24) { h ->
                    (hoursArr.opt(h) as? Number)?.toLong()?.coerceIn(0L, MAX_HOUR_SECONDS) ?: 0L
                }
            } else null

            val appsArr = o.optJSONArray("apps")
            val apps = ArrayList<ScreenTimeApp>()
            if (appsArr != null) {
                val limit = minOf(appsArr.length(), 50)
                for (j in 0 until limit) {
                    val a = appsArr.optJSONObject(j) ?: continue
                    val appSec = (a.opt("s") as? Number)?.toLong()?.coerceIn(0L, MAX_DAY_SECONDS) ?: continue
                    if (appSec <= 0L) continue
                    val id = a.optString("id").trim()
                    val name = a.optString("name").trim().ifBlank { id }
                    if (id.isBlank() && name.isBlank()) continue
                    apps.add(ScreenTimeApp(id = id.ifBlank { name }, name = name, seconds = appSec))
                }
            }

            byDay[day] = ScreenTimeDay(day = day, seconds = seconds, hours = hours, apps = apps)
        }
        return byDay.values.toList().takeLast(maxDays)
    }

    private class MergedApp(
        val primaryId: String,
        var displayName: String,
        var seconds: Long,
        val ids: MutableSet<String>,
        val names: MutableSet<String>,
    )

    /**
     * Combines screen time from this phone ([localDays]) and all paired peers ([peerSnapshots])
     * into a unified cross-device summary for the widget:
     * - Today's combined total across all reporting devices
     * - 7-day combined daily totals + prior-day average + vs-average delta
     * - Today's combined 24-hour buckets (for hourly cumulative fallback)
     * - Today's top [maxApps] apps merged across devices (same `id` OR same lowercase `name`)
     */
    fun combineScreenTime(
        localName: String,
        localDays: List<ScreenTimeDay>,
        peerSnapshots: List<PeerScreenTimeSnapshot>,
        todayKey: String,
        maxApps: Int = MAX_APP_ROWS,
        maxDays: Int = MAX_SCREEN_TIME_DAYS,
    ): CombinedScreenTimeSummary {
        val minDayKey = try {
            LocalDate.parse(todayKey).minusDays((maxDays - 1).coerceAtLeast(0).toLong()).toString()
        } catch (_: Throwable) {
            ""
        }

        fun inWindow(dayKey: String): Boolean =
            dayKey <= todayKey && (minDayKey.isEmpty() || dayKey >= minDayKey)

        val dailyTotals = TreeMap<String, Long>()
        val hourly = LongArray(24)
        val mergedApps = ArrayList<MergedApp>()
        val deviceNames = ArrayList<String>()
        val deviceTodayTotals = LinkedHashMap<String, Long>()

        fun addApp(app: ScreenTimeApp) {
            if (app.seconds <= 0L) return
            val normId = app.id.trim().lowercase()
            val normName = normalizeName(app.name)
            val existing = mergedApps.firstOrNull { m ->
                (normId.isNotEmpty() && normId in m.ids) || (normName.isNotEmpty() && normName in m.names)
            }
            if (existing != null) {
                existing.seconds += app.seconds
                if (normId.isNotEmpty()) existing.ids.add(normId)
                if (normName.isNotEmpty()) existing.names.add(normName)
                if (existing.displayName.isBlank() && app.name.isNotBlank()) {
                    existing.displayName = app.name
                }
            } else {
                val ids = mutableSetOf<String>()
                val names = mutableSetOf<String>()
                if (normId.isNotEmpty()) ids.add(normId)
                if (normName.isNotEmpty()) names.add(normName)
                mergedApps.add(
                    MergedApp(
                        primaryId = app.id.ifBlank { app.name },
                        displayName = app.name.ifBlank { app.id },
                        seconds = app.seconds,
                        ids = ids,
                        names = names,
                    ),
                )
            }
        }

        fun ingestDevice(deviceName: String, days: List<ScreenTimeDay>) {
            val filtered = days.filter { inWindow(it.day) }
            if (filtered.isEmpty()) return
            val cleanName = deviceName.trim()
            if (cleanName.isNotEmpty() && cleanName !in deviceNames) {
                deviceNames.add(cleanName)
            }
            var deviceTodaySec = 0L
            for (d in filtered) {
                val sec = d.seconds.coerceAtLeast(0L)
                dailyTotals[d.day] = (dailyTotals[d.day] ?: 0L) + sec
                if (d.day == todayKey) {
                    deviceTodaySec += sec
                    val h = d.hours
                    if (h != null && h.size == 24) {
                        for (i in 0 until 24) hourly[i] += h[i].coerceAtLeast(0L)
                    }
                    for (app in d.apps) addApp(app)
                }
            }
            if (cleanName.isNotEmpty()) {
                deviceTodayTotals[cleanName] = (deviceTodayTotals[cleanName] ?: 0L) + deviceTodaySec
            }
        }

        ingestDevice(localName.ifBlank { "This phone" }, localDays)
        for (peer in peerSnapshots) {
            ingestDevice(peer.peerName.ifBlank { "Device" }, peer.days)
        }

        if (deviceNames.isNotEmpty() && todayKey !in dailyTotals) {
            dailyTotals[todayKey] = 0L
        }

        val dailyList = dailyTotals.entries.map { it.key to it.value }.takeLast(maxDays)
        val todaySeconds = dailyTotals[todayKey] ?: 0L

        val priorValues = dailyList.filter { it.first < todayKey && it.second > 0L }.map { it.second }
        val averageSeconds = if (priorValues.isNotEmpty()) priorValues.sum() / priorValues.size else null
        val deltaPercent = if (averageSeconds != null && averageSeconds > 0L) {
            Math.round(((todaySeconds - averageSeconds) * 100.0) / averageSeconds).toInt()
        } else null

        val topRaw = if (maxApps > 0) {
            mergedApps
                .sortedWith(compareByDescending<MergedApp> { it.seconds }.thenBy { it.displayName.lowercase() })
                .take(maxApps)
        } else emptyList()

        val maxAppSec = topRaw.maxOfOrNull { it.seconds } ?: 0L
        val denom = maxOf(todaySeconds, maxAppSec, 1L)
        val topApps = topRaw.map { app ->
            val pct = ((app.seconds * 100L) / denom).toInt().coerceIn(3, 100)
            AppUsageRow(
                id = app.primaryId,
                name = app.displayName,
                seconds = app.seconds,
                barPercent = pct,
            )
        }

        val deviceTotals = deviceTodayTotals.entries
            .map { it.key to it.value }
            .sortedWith(compareByDescending<Pair<String, Long>> { it.second }.thenBy { it.first.lowercase() })

        return CombinedScreenTimeSummary(
            todaySeconds = todaySeconds,
            dailySeconds = dailyList,
            hourlySeconds = hourly.toList(),
            averageSeconds = averageSeconds,
            deltaPercent = deltaPercent,
            topApps = topApps,
            deviceCount = deviceNames.size,
            deviceNames = deviceNames,
            deviceTotals = deviceTotals,
        )
    }

    /**
     * Computes a guaranteed non-clipping, zero-dead-space dp layout for the Screen Time widget at
     * any live launcher dimensions ([widthDp] x [heightDp]).
     */
    fun computeScreenTimeLayout(
        widthDp: Float,
        heightDp: Float,
        appCount: Int,
        deviceTotalsCount: Int = 0,
    ): ScreenTimeLayout {
        val w = widthDp.coerceAtLeast(140f)
        val h = heightDp.coerceAtLeast(88f)
        val ultraCompact = h < 120f
        val compact = h < 140f
        val tall = h >= 215f

        val padX = if (w < 240f) 13f else 16f
        val topPad = when {
            ultraCompact -> 7.5f
            compact -> 9.5f
            tall -> 12.5f
            else -> 10.5f
        }
        val headlineSp = when {
            ultraCompact -> 19.5f
            compact -> 22f
            tall -> 27.5f
            else -> 25f
        }
        val subtitleSp = when {
            ultraCompact -> 10f
            compact -> 10.5f
            else -> 11.5f
        }
        val headerH = headlineSp * 1.08f + 2f + subtitleSp * 1.20f
        val showWeekdayLabels = h >= 128f
        val headerToChartGap = when {
            ultraCompact -> 3f
            compact -> 3.5f
            else -> 4.5f
        }
        val chartH = when {
            h < 128f -> ((h - 96f) * 0.30f + 21f).coerceIn(18f, 30f)
            compact -> 35f
            !tall -> (41f + (h - 140f) * 0.14f).coerceIn(41f, 51f)
            else -> (52f + (h - 215f) * 0.12f).coerceIn(52f, 62f)
        }
        val chartToDividerGap = when {
            ultraCompact -> 3f
            compact -> 3.5f
            else -> 4.5f
        }

        val chartTop = topPad + headerH + headerToChartGap
        val dividerY = chartTop + chartH + chartToDividerGap
        val lowerH = (h - dividerY).coerceAtLeast(0f)

        val lowerPadTop = when {
            ultraCompact -> 3.5f
            compact -> 5f
            tall -> 6.5f
            else -> 5.5f
        }
        val lowerPadBottom = when {
            ultraCompact -> 4f
            compact -> 5.5f
            tall -> 7.5f
            else -> 6f
        }
        val rowH = when {
            ultraCompact -> 18.5f
            compact -> 20.5f
            else -> 21f
        }
        val badgeSize = when {
            ultraCompact -> 13.5f
            compact -> 14.5f
            else -> 15.5f
        }
        val minRowGap = when {
            ultraCompact -> 3.5f
            tall -> 4f
            else -> 4.5f
        }
        val footerH = 16.5f
        val footerGap = 5.5f
        // Only reveal the per-device footer strip once at least 3 full rows still fit above it.
        val minThreeRowsH = 3f * rowH + 2f * minRowGap
        val showDeviceFooter = tall && deviceTotalsCount >= 2 &&
            lowerH >= (lowerPadTop + lowerPadBottom + footerH + footerGap + minThreeRowsH)
        val footerReserve = if (showDeviceFooter) (footerH + footerGap) else 0f
        val availAppsH = (lowerH - lowerPadTop - lowerPadBottom - footerReserve).coerceAtLeast(0f)

        val maxFittingRows = if (availAppsH < rowH) {
            0
        } else {
            ((availAppsH + minRowGap) / (rowH + minRowGap)).toInt().coerceIn(0, MAX_APP_ROWS)
        }
        val visibleRows = appCount.coerceIn(0, maxFittingRows)

        val rowGap: Float
        val rowStartY: Float
        when {
            visibleRows <= 0 -> {
                rowGap = 0f
                rowStartY = dividerY + lowerPadTop
            }
            visibleRows == 1 -> {
                val extra = (availAppsH - rowH).coerceAtLeast(0f)
                rowGap = 0f
                rowStartY = dividerY + lowerPadTop + (extra * 0.42f).coerceAtMost(10f)
            }
            else -> {
                val totalRowH = visibleRows * rowH
                val extra = (availAppsH - totalRowH).coerceAtLeast(0f)
                rowGap = (extra / (visibleRows - 1)).coerceIn(minRowGap, 13f)
                val usedH = totalRowH + rowGap * (visibleRows - 1)
                val leftover = (availAppsH - usedH).coerceAtLeast(0f)
                rowStartY = dividerY + lowerPadTop + leftover * 0.35f
            }
        }
        val footerY = if (showDeviceFooter) (h - lowerPadBottom - footerH) else h

        return ScreenTimeLayout(
            widthDp = w,
            heightDp = h,
            padX = padX,
            topPad = topPad,
            headlineSp = headlineSp,
            subtitleSp = subtitleSp,
            headerH = headerH,
            chartTop = chartTop,
            chartH = chartH,
            showWeekdayLabels = showWeekdayLabels,
            dividerY = dividerY,
            lowerPadTop = lowerPadTop,
            lowerPadBottom = lowerPadBottom,
            rowStartY = rowStartY,
            rowH = rowH,
            rowGap = rowGap,
            badgeSize = badgeSize,
            visibleRows = visibleRows,
            showDeviceFooter = showDeviceFooter,
            footerY = footerY,
            footerH = footerH,
        )
    }

    /** Serializes peer battery entries (including accessories) to JSON for SharedPreferences storage. */
    fun serializePeers(entries: Collection<BatteryEntry>): String {
        val arr = JSONArray()
        for (e in entries) {
            val o = JSONObject()
                .put("id", e.id)
                .put("name", e.name)
                .put("plat", e.plat)
                .put("pct", clampPercent(e.pct))
                .put("charging", e.charging)
                .put("connected", e.connected)
                .put("updatedAt", e.updatedAt)
            if (e.kind.isNotBlank()) o.put("kind", e.kind)
            if (e.hostPeerId != null) o.put("hostPeerId", e.hostPeerId)
            arr.put(o)
        }
        return arr.toString()
    }

    /** Parses cached peer battery entries from SharedPreferences JSON; ignores corrupt entries. */
    fun deserializePeers(raw: String?): Map<String, BatteryEntry> {
        if (raw.isNullOrBlank()) return emptyMap()
        val arr = try { JSONArray(raw) } catch (_: Throwable) { return emptyMap() }
        val out = LinkedHashMap<String, BatteryEntry>()
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val id = o.optString("id").takeIf { it.isNotBlank() } ?: continue
            if (!o.has("pct")) continue
            val pct = o.optInt("pct", -1)
            if (pct !in 0..100) continue
            val hostPeerId = if (o.has("hostPeerId") && !o.isNull("hostPeerId")) {
                o.optString("hostPeerId").takeIf { it.isNotBlank() }
            } else null
            out[id] = BatteryEntry(
                id = id,
                name = o.optString("name").ifBlank { "Device" },
                plat = o.optString("plat").ifBlank { "macos" },
                pct = pct,
                charging = o.optBoolean("charging", false),
                connected = o.optBoolean("connected", false),
                updatedAt = o.optLong("updatedAt", 0L),
                isLocal = false,
                kind = o.optString("kind", ""),
                hostPeerId = hostPeerId,
            )
        }
        return out
    }

    /** Serializes cached peer Screen Time snapshots to JSON for SharedPreferences storage. */
    fun serializePeerScreenTime(snapshots: Collection<PeerScreenTimeSnapshot>): String {
        val arr = JSONArray()
        for (s in snapshots) {
            val daysArr = JSONArray()
            for (d in s.days) {
                val dObj = JSONObject()
                    .put("day", d.day)
                    .put("s", d.seconds)
                d.hours?.takeIf { it.size == 24 }?.let { h ->
                    dObj.put("hours", JSONArray().apply { h.forEach { put(it) } })
                }
                if (d.apps.isNotEmpty()) {
                    dObj.put(
                        "apps",
                        JSONArray().apply {
                            d.apps.forEach { a ->
                                put(JSONObject().put("id", a.id).put("name", a.name).put("s", a.seconds))
                            }
                        },
                    )
                }
                daysArr.put(dObj)
            }
            arr.put(
                JSONObject()
                    .put("peerId", s.peerId)
                    .put("peerName", s.peerName)
                    .put("peerPlat", s.peerPlat)
                    .put("updatedAt", s.updatedAt)
                    .put("days", daysArr),
            )
        }
        return arr.toString()
    }

    /** Deserializes cached peer Screen Time snapshots from SharedPreferences JSON. */
    fun deserializePeerScreenTime(raw: String?): Map<String, PeerScreenTimeSnapshot> {
        if (raw.isNullOrBlank()) return emptyMap()
        val arr = try { JSONArray(raw) } catch (_: Throwable) { return emptyMap() }
        val out = LinkedHashMap<String, PeerScreenTimeSnapshot>()
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val peerId = o.optString("peerId").takeIf { it.isNotBlank() } ?: continue
            val days = parseScreenTimeDays(o, maxDays = MAX_SCREEN_TIME_DAYS)
            if (days.isEmpty()) continue
            out[peerId] = PeerScreenTimeSnapshot(
                peerId = peerId,
                peerName = o.optString("peerName").ifBlank { "Device" },
                peerPlat = o.optString("peerPlat").ifBlank { "macos" },
                updatedAt = o.optLong("updatedAt", 0L),
                days = days,
            )
        }
        return out
    }
}
