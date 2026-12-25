package com.shazan.airbridge.widget

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import com.shazan.airbridge.R
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.Identity
import com.shazan.airbridge.connection.pairing.PairStore
import com.shazan.airbridge.phone.BluetoothBattery
import com.shazan.airbridge.phone.DeviceBattery
import org.json.JSONObject

/**
 * Persisted cache of peer battery readings (and their Bluetooth accessories) received via
 * `dev_battery` (§14), plus live local battery & local Bluetooth accessory readings for the
 * Batteries home-screen widget.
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

    /** Handles an incoming `dev_battery` message (including optional `accessories`) from a connected peer (§14). */
    fun onBatteryMessage(ctx: Context, peerId: String, peerName: String, peerPlat: String, msg: JSONObject) {
        val parsed = WidgetFormat.parseDevBattery(msg) ?: return
        val (pct, charging) = parsed
        val now = System.currentTimeMillis()
        val resolvedName = peerName.ifBlank { PairStore.get(peerId)?.name ?: ctx.getString(R.string.plat_device) }
        val resolvedPlat = peerPlat.ifBlank { PairStore.get(peerId)?.plat ?: "macos" }
        val accessories = WidgetFormat.parseDevBatteryAccessories(msg, peerId, now)

        synchronized(this) {
            val map = loadLocked(ctx)
            map[peerId] = BatteryEntry(
                id = peerId,
                name = resolvedName,
                plat = resolvedPlat,
                pct = pct,
                charging = charging,
                connected = true,
                updatedAt = now,
                isLocal = false,
                kind = WidgetFormat.defaultKindForPlatform(resolvedPlat),
                hostPeerId = null,
            )
            // Replace previous accessories belonging to this peer (deduplicated within the payload).
            val oldAccKeys = map.values.filter { it.hostPeerId == peerId }.map { it.id }
            for (k in oldAccKeys) map.remove(k)
            val keptPeerAccessories = ArrayList<BatteryEntry>(accessories.size)
            for (acc in accessories) {
                if (keptPeerAccessories.none { WidgetFormat.isSameAccessory(it, acc) }) {
                    keptPeerAccessories.add(acc)
                    map[acc.id] = acc
                }
            }
            persistLocked(ctx, map)
        }
        AirBridgeWidgets.refreshBattery(ctx)
    }

    /** Marks a cached peer connected when its session becomes ready. */
    fun onPeerReady(ctx: Context, peerId: String, peerName: String, peerPlat: String) {
        var changed = false
        synchronized(this) {
            val map = loadLocked(ctx)
            val existing = map[peerId] ?: return@synchronized
            val nextPlat = peerPlat.ifBlank { existing.plat }
            val next = existing.copy(
                name = peerName.ifBlank { existing.name },
                plat = nextPlat,
                kind = existing.kind.ifBlank { WidgetFormat.defaultKindForPlatform(nextPlat) },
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

    /** Marks a cached peer disconnected while keeping its last reading as recently-seen, and clears its accessories. */
    fun onPeerGone(ctx: Context, peerId: String) {
        synchronized(this) {
            val map = loadLocked(ctx)
            var changed = false
            val existing = map[peerId]
            if (existing != null && existing.connected) {
                map[peerId] = existing.copy(connected = false)
                changed = true
            }
            val accKeys = map.values.filter { it.hostPeerId == peerId }.map { it.id }
            for (k in accKeys) {
                if (map.remove(k) != null) changed = true
            }
            if (changed) persistLocked(ctx, map)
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

    /** Drops a peer's battery cache (and its accessories) when the device is forgotten or unpaired. */
    fun remove(ctx: Context, peerId: String) {
        synchronized(this) {
            val map = loadLocked(ctx)
            var changed = map.remove(peerId) != null
            val accKeys = map.values.filter { it.hostPeerId == peerId }.map { it.id }
            for (k in accKeys) {
                if (map.remove(k) != null) changed = true
            }
            if (changed) persistLocked(ctx, map)
        }
    }

    /** Returns cached peers and their connected accessories reconciled with live connection state. */
    fun readPeers(ctx: Context): List<BatteryEntry> {
        val snapshot = synchronized(this) { loadLocked(ctx).values.toList() }
        val pairedById = try { PairStore.all().associateBy { it.id } } catch (_: Throwable) { emptyMap() }
        val liveIds = try { ConnectionHub.readySessions().mapNotNull { it.peerId }.toSet() } catch (_: Throwable) { emptySet() }
        val now = System.currentTimeMillis()
        val staleIds = mutableListOf<String>()
        val result = ArrayList<BatteryEntry>(snapshot.size)
        val seenPeerAccessories = ArrayList<BatteryEntry>()
        for (entry in snapshot) {
            val hostId = entry.hostPeerId
            if (hostId != null) {
                if ((pairedById.isNotEmpty() && hostId !in pairedById) || hostId !in liveIds) {
                    staleIds.add(entry.id)
                    continue
                }
                if (seenPeerAccessories.any { it.hostPeerId == hostId && WidgetFormat.isSameAccessory(it, entry) }) {
                    staleIds.add(entry.id)
                    continue
                }
                val activeEntry = entry.copy(connected = true)
                seenPeerAccessories.add(activeEntry)
                result.add(activeEntry)
                continue
            }
            val paired = pairedById[entry.id]
            if (pairedById.isNotEmpty() && paired == null) {
                staleIds.add(entry.id)
                continue
            }
            if ((now - entry.updatedAt) > WidgetFormat.RECENT_PEER_TTL_MS && entry.id !in liveIds) {
                staleIds.add(entry.id)
                continue
            }
            val resolvedPlat = paired?.plat?.takeIf { it.isNotBlank() } ?: entry.plat
            result.add(
                entry.copy(
                    name = paired?.name?.takeIf { it.isNotBlank() } ?: entry.name,
                    plat = resolvedPlat,
                    kind = entry.kind.ifBlank { WidgetFormat.defaultKindForPlatform(resolvedPlat) },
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

    /** Reads connected Bluetooth accessories paired directly to this phone. */
    fun readLocalAccessories(ctx: Context): List<BatteryEntry> {
        val now = System.currentTimeMillis()
        return BluetoothBattery.readConnected(ctx).map { acc ->
            val altNames = buildSet {
                if (acc.name.isNotBlank()) add(acc.name)
                if (acc.hardwareName.isNotBlank()) add(acc.hardwareName)
            }
            val resolvedId = if (acc.address.isNotBlank()) "bt:${acc.address}" else acc.id
            BatteryEntry(
                id = resolvedId,
                name = acc.name,
                plat = "accessory",
                pct = acc.pct,
                charging = acc.charging,
                connected = true,
                updatedAt = now,
                isLocal = false,
                kind = acc.kind,
                hostPeerId = null,
                altNames = altNames,
            )
        }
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
            kind = "phone",
            hostPeerId = null,
        )
    }

    private fun readFromBatteryManager(ctx: Context): DeviceBattery.Level? = try {
        val bm = ctx.getSystemService(BatteryManager::class.java) ?: return null
        val pct = bm.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
        if (pct !in 0..100) null else DeviceBattery.Level(pct, bm.isCharging)
    } catch (_: Throwable) { null }
}
