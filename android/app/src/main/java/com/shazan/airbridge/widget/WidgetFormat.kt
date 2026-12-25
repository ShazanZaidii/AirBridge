package com.shazan.airbridge.widget

import com.shazan.airbridge.phone.screentime.ScreenTimeCompute
import org.json.JSONArray
import org.json.JSONObject

/** One device row shown in the Batteries home-screen widget. */
data class BatteryEntry(
    val id: String,
    val name: String,
    val plat: String,
    val pct: Int,
    val charging: Boolean,
    val connected: Boolean,
    val updatedAt: Long,
    val isLocal: Boolean = false,
)

/** One app row shown in the Screen Time home-screen widget. */
data class AppUsageRow(
    val id: String,
    val name: String,
    val seconds: Long,
    val barPercent: Int,
)

/** Today's summary rendered by the Screen Time widget. */
data class ScreenTimeSummary(
    val totalSeconds: Long,
    val topApps: List<AppUsageRow>,
)

/**
 * Pure formatting, sorting, filtering and persistence helpers for the home-screen widgets.
 * Kept free of Android framework types so [WidgetFormatTest] verifies it directly on the JVM.
 */
object WidgetFormat {
    const val MAX_BATTERY_ROWS = 4
    const val MAX_APP_ROWS = 3
    /** Keep recently-seen paired devices visible for up to 24 hours after disconnect. */
    const val RECENT_PEER_TTL_MS = 24L * 60 * 60 * 1000

    fun clampPercent(pct: Int): Int = pct.coerceIn(0, 100)

    fun formatPercent(pct: Int): String = "${clampPercent(pct)}%"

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
     * Builds the ordered list of rows for the Batteries widget:
     * this phone first, then connected peers (newest first, then name), then recently-seen peers within [ttlMs].
     */
    fun selectBatteryRows(
        local: BatteryEntry?,
        peers: List<BatteryEntry>,
        nowMs: Long,
        maxRows: Int = MAX_BATTERY_ROWS,
        ttlMs: Long = RECENT_PEER_TTL_MS,
    ): List<BatteryEntry> {
        if (maxRows <= 0) return emptyList()
        val freshPeers = peers
            .filter { p -> p.connected || (nowMs - p.updatedAt) <= ttlMs }
            .sortedWith(
                compareByDescending<BatteryEntry> { it.connected }
                    .thenByDescending { it.updatedAt }
                    .thenBy { it.name.lowercase() }
                    .thenBy { it.id },
            )
        val out = ArrayList<BatteryEntry>(maxRows)
        if (local != null) out.add(local.copy(pct = clampPercent(local.pct), isLocal = true, connected = true))
        for (p in freshPeers) {
            if (out.size >= maxRows) break
            out.add(p.copy(pct = clampPercent(p.pct), isLocal = false))
        }
        return out
    }

    /** Builds the Screen Time widget summary (today's total + top apps with proportional 0..100 bars). */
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

    /** Serializes peer battery entries to JSON for SharedPreferences storage. */
    fun serializePeers(entries: Collection<BatteryEntry>): String {
        val arr = JSONArray()
        for (e in entries) {
            arr.put(
                JSONObject()
                    .put("id", e.id)
                    .put("name", e.name)
                    .put("plat", e.plat)
                    .put("pct", clampPercent(e.pct))
                    .put("charging", e.charging)
                    .put("connected", e.connected)
                    .put("updatedAt", e.updatedAt),
            )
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
            out[id] = BatteryEntry(
                id = id,
                name = o.optString("name").ifBlank { "Device" },
                plat = o.optString("plat").ifBlank { "macos" },
                pct = pct,
                charging = o.optBoolean("charging", false),
                connected = o.optBoolean("connected", false),
                updatedAt = o.optLong("updatedAt", 0L),
                isLocal = false,
            )
        }
        return out
    }
}
