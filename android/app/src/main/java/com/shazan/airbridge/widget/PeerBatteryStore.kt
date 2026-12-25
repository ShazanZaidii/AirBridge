package com.shazan.airbridge.widget

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import com.shazan.airbridge.R
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.Identity
import com.shazan.airbridge.connection.pairing.PairStore
import com.shazan.airbridge.phone.DeviceBattery
import org.json.JSONObject

/**
 * Persisted cache of peer battery readings received via `dev_battery` (§14), plus live local
 * battery reading via [BatteryManager] for the Batteries home-screen widget.
 */
object PeerBatteryStore {
    private const val PREFS = "airbridge_widget_battery"
    private const val KEY_PEERS = "peers_json"
    private const val LOCAL_ID = "__local__"

    private var cache: MutableMap<String, BatteryEntry>? = null

    @Synchronized
    private fun loadLocked(ctx: Context): MutableMap<String, BatteryEntry> {
        cache?.let { return it }
        val prefs = ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val loaded = WidgetFormat.deserializePeers(prefs.getString(KEY_PEERS, null)).toMutableMap()
        cache = loaded
        return loaded
    }

    @Synchronized
    private fun persistLocked(ctx: Context, map: Map<String, BatteryEntry>) {
        val prefs = ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        prefs.edit().putString(KEY_PEERS, WidgetFormat.serializePeers(map.values)).apply()
    }

    /** Handles an incoming `dev_battery` message from a connected peer (§14). */
    fun onBatteryMessage(ctx: Context, peerId: String, peerName: String, peerPlat: String, msg: JSONObject) {
        val parsed = WidgetFormat.parseDevBattery(msg) ?: return
        val (pct, charging) = parsed
        val resolvedName = peerName.ifBlank { PairStore.get(peerId)?.name ?: ctx.getString(R.string.plat_device) }
        val resolvedPlat = peerPlat.ifBlank { PairStore.get(peerId)?.plat ?: "macos" }
        synchronized(this) {
            val map = loadLocked(ctx)
            map[peerId] = BatteryEntry(
                id = peerId,
                name = resolvedName,
                plat = resolvedPlat,
                pct = pct,
                charging = charging,
                connected = true,
                updatedAt = System.currentTimeMillis(),
                isLocal = false,
            )
            persistLocked(ctx, map)
        }
        AirBridgeWidgets.refreshAll(ctx)
    }

    /** Marks a cached peer connected when its session becomes ready. */
    fun onPeerReady(ctx: Context, peerId: String, peerName: String, peerPlat: String) {
        var changed = false
        synchronized(this) {
            val map = loadLocked(ctx)
            val existing = map[peerId] ?: return@synchronized
            val next = existing.copy(
                name = peerName.ifBlank { existing.name },
                plat = peerPlat.ifBlank { existing.plat },
                connected = true,
            )
            if (next != existing) {
                map[peerId] = next
                persistLocked(ctx, map)
                changed = true
            }
        }
        if (changed) AirBridgeWidgets.refreshBattery(ctx)
    }

    /** Marks a cached peer disconnected while keeping its last reading as recently-seen. */
    fun onPeerGone(ctx: Context, peerId: String) {
        synchronized(this) {
            val map = loadLocked(ctx)
            val existing = map[peerId] ?: return@synchronized
            if (!existing.connected) return@synchronized
            map[peerId] = existing.copy(connected = false)
            persistLocked(ctx, map)
        }
    }

    /** Updates a cached peer's name after a remote rename. */
    fun onPeerRenamed(ctx: Context, peerId: String, newName: String) {
        if (newName.isBlank()) return
        synchronized(this) {
            val map = loadLocked(ctx)
            val existing = map[peerId] ?: return@synchronized
            if (existing.name == newName) return@synchronized
            map[peerId] = existing.copy(name = newName)
            persistLocked(ctx, map)
        }
    }

    /** Drops a peer's battery cache when the device is forgotten or unpaired. */
    fun remove(ctx: Context, peerId: String) {
        synchronized(this) {
            val map = loadLocked(ctx)
            if (map.remove(peerId) != null) persistLocked(ctx, map)
        }
    }

    /** Returns cached peers reconciled with live connection state and paired device names. */
    fun readPeers(ctx: Context): List<BatteryEntry> {
        val snapshot = synchronized(this) { loadLocked(ctx).values.toList() }
        val pairedById = try { PairStore.all().associateBy { it.id } } catch (_: Throwable) { emptyMap() }
        val liveIds = try { ConnectionHub.readySessions().mapNotNull { it.peerId }.toSet() } catch (_: Throwable) { emptySet() }
        val now = System.currentTimeMillis()
        val staleIds = mutableListOf<String>()
        val result = ArrayList<BatteryEntry>(snapshot.size)
        for (entry in snapshot) {
            val paired = pairedById[entry.id]
            if (pairedById.isNotEmpty() && paired == null) {
                staleIds.add(entry.id)
                continue
            }
            if ((now - entry.updatedAt) > WidgetFormat.RECENT_PEER_TTL_MS && entry.id !in liveIds) {
                staleIds.add(entry.id)
                continue
            }
            result.add(
                entry.copy(
                    name = paired?.name?.takeIf { it.isNotBlank() } ?: entry.name,
                    plat = paired?.plat?.takeIf { it.isNotBlank() } ?: entry.plat,
                    connected = entry.id in liveIds,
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

    /** Reads this phone's current battery level and charging state. */
    fun readLocalBattery(ctx: Context): BatteryEntry? {
        val app = ctx.applicationContext
        val sticky = try {
            app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        } catch (_: Throwable) { null }
        val level = sticky?.let { DeviceBattery.read(it) } ?: readFromBatteryManager(app) ?: return null
        val localName = try {
            Identity.name.takeIf { it.isNotBlank() }
        } catch (_: Throwable) { null } ?: app.getString(R.string.widget_battery_this_phone)
        return BatteryEntry(
            id = LOCAL_ID,
            name = localName,
            plat = "android",
            pct = level.pct,
            charging = level.charging,
            connected = true,
            updatedAt = System.currentTimeMillis(),
            isLocal = true,
        )
    }

    private fun readFromBatteryManager(ctx: Context): DeviceBattery.Level? = try {
        val bm = ctx.getSystemService(BatteryManager::class.java) ?: return null
        val pct = bm.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
        if (pct !in 0..100) null else DeviceBattery.Level(pct, bm.isCharging)
    } catch (_: Throwable) { null }
}
