package com.shazan.airbridge.widget

import android.content.Context
import android.os.SystemClock
import android.util.Log
import com.shazan.airbridge.R
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.pairing.PairStore
import com.shazan.airbridge.phone.screentime.ScreenTimeReporter
import org.json.JSONObject
import java.util.TreeMap
import java.util.concurrent.ConcurrentHashMap

/**
 * Persisted cache of peer screen-time reports received via `screen_time` (§15), used to render
 * combined cross-device Screen Time on the Android home-screen widget.
 */
object PeerScreenTimeStore {
    private const val TAG = "AirBridge.PeerScreenTime"
    private const val PREFS = "airbridge_widget_screentime"
    private const val KEY_PEERS = "peers_json"
    private const val REQUEST_THROTTLE_MS = 15_000L

    private var cache: MutableMap<String, PeerScreenTimeSnapshot>? = null
    private val lastRequestAt = ConcurrentHashMap<String, Long>()

    @Synchronized
    private fun loadLocked(ctx: Context): MutableMap<String, PeerScreenTimeSnapshot> {
        cache?.let { return it }
        val prefs = ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val loaded = WidgetFormat.deserializePeerScreenTime(prefs.getString(KEY_PEERS, null)).toMutableMap()
        cache = loaded
        return loaded
    }

    @Synchronized
    private fun persistLocked(ctx: Context, map: Map<String, PeerScreenTimeSnapshot>) {
        val prefs = ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        prefs.edit().putString(KEY_PEERS, WidgetFormat.serializePeerScreenTime(map.values)).apply()
    }

    /** Handles an incoming `screen_time` message (§15) from a paired peer. */
    fun onScreenTimeMessage(ctx: Context, peerId: String, peerName: String, peerPlat: String, msg: JSONObject) {
        val incoming = WidgetFormat.parseScreenTimeDays(msg, maxDays = WidgetFormat.MAX_SCREEN_TIME_DAYS)
        if (incoming.isEmpty()) return
        val resolvedName = peerName.ifBlank { PairStore.get(peerId)?.name ?: ctx.getString(R.string.plat_device) }
        val resolvedPlat = peerPlat.ifBlank { PairStore.get(peerId)?.plat ?: "macos" }
        val now = System.currentTimeMillis()

        synchronized(this) {
            val map = loadLocked(ctx)
            val merged = TreeMap<String, ScreenTimeDay>()
            map[peerId]?.days?.forEach { merged[it.day] = it }
            incoming.forEach { merged[it.day] = it }
            val trimmed = merged.values.toList().takeLast(WidgetFormat.MAX_SCREEN_TIME_DAYS)
            map[peerId] = PeerScreenTimeSnapshot(
                peerId = peerId,
                peerName = resolvedName,
                peerPlat = resolvedPlat,
                updatedAt = now,
                days = trimmed,
            )
            persistLocked(ctx, map)
        }
        AirBridgeWidgets.refreshScreenTime(ctx)
    }

    /** Updates cached peer metadata when a session connects and requests fresh screen time if supported. */
    fun onPeerReady(ctx: Context, peerId: String, peerName: String, peerPlat: String, caps: Set<String>) {
        var changed = false
        synchronized(this) {
            val map = loadLocked(ctx)
            val existing = map[peerId]
            if (existing != null) {
                val next = existing.copy(
                    peerName = peerName.ifBlank { existing.peerName },
                    peerPlat = peerPlat.ifBlank { existing.peerPlat },
                )
                if (next != existing) {
                    map[peerId] = next
                    persistLocked(ctx, map)
                    changed = true
                }
            }
        }
        if (changed) AirBridgeWidgets.refreshScreenTime(ctx)
        if (ScreenTimeReporter.CAP_SOURCE in caps) {
            sendRequestThrottled(peerId)
        }
    }

    /** Asks every ready peer advertising `screentime_source` for a fresh report (throttled per peer). */
    fun requestFresh(ctx: Context) {
        val sessions = try { ConnectionHub.readySessions() } catch (_: Throwable) { return }
        for (s in sessions) {
            val id = s.peerId ?: continue
            if (ScreenTimeReporter.CAP_SOURCE in s.info().caps) {
                sendRequestThrottled(id)
            }
        }
    }

    private fun sendRequestThrottled(peerId: String) {
        val now = SystemClock.elapsedRealtime()
        val prev = lastRequestAt[peerId] ?: 0L
        if (prev != 0L && (now - prev) < REQUEST_THROTTLE_MS) return
        lastRequestAt[peerId] = now
        try {
            ConnectionHub.send(peerId, JSONObject().put("t", "screen_time_request"))
        } catch (t: Throwable) {
            Log.w(TAG, "screen_time_request failed", t)
        }
    }

    /** Updates a cached peer's name after a remote rename. */
    fun onPeerRenamed(ctx: Context, peerId: String, newName: String) {
        if (newName.isBlank()) return
        var changed = false
        synchronized(this) {
            val map = loadLocked(ctx)
            val existing = map[peerId] ?: return@synchronized
            if (existing.peerName == newName) return@synchronized
            map[peerId] = existing.copy(peerName = newName)
            persistLocked(ctx, map)
            changed = true
        }
        if (changed) AirBridgeWidgets.refreshScreenTime(ctx)
    }

    /** Drops a peer's cached screen time when forgotten or unpaired. */
    fun remove(ctx: Context, peerId: String) {
        lastRequestAt.remove(peerId)
        var changed = false
        synchronized(this) {
            val map = loadLocked(ctx)
            if (map.remove(peerId) != null) {
                persistLocked(ctx, map)
                changed = true
            }
        }
        if (changed) AirBridgeWidgets.refreshScreenTime(ctx)
    }

    /** Returns cached snapshots reconciled against paired devices. */
    fun readSnapshots(ctx: Context): List<PeerScreenTimeSnapshot> {
        val snapshot = synchronized(this) { loadLocked(ctx).values.toList() }
        val pairedById = try { PairStore.all().associateBy { it.id } } catch (_: Throwable) { emptyMap() }
        val staleIds = mutableListOf<String>()
        val result = ArrayList<PeerScreenTimeSnapshot>(snapshot.size)
        for (entry in snapshot) {
            val paired = pairedById[entry.peerId]
            if (pairedById.isNotEmpty() && paired == null) {
                staleIds.add(entry.peerId)
                continue
            }
            result.add(
                entry.copy(
                    peerName = paired?.name?.takeIf { it.isNotBlank() } ?: entry.peerName,
                    peerPlat = paired?.plat?.takeIf { it.isNotBlank() } ?: entry.peerPlat,
                ),
            )
        }
        if (staleIds.isNotEmpty()) {
            synchronized(this) {
                val map = loadLocked(ctx)
                var removed = false
                for (id in staleIds) if (map.remove(id) != null) removed = true
                if (removed) persistLocked(ctx, map)
            }
        }
        return result
    }
}
