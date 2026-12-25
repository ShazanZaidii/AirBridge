package com.shazan.airbridge.phone

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothClass
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.content.ContextCompat
import com.shazan.airbridge.phone.calls.CallAudioInfo
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap

/**
 * Reads battery levels of connected Bluetooth accessories bonded to this phone.
 *
 * Uses safe reflection on `BluetoothDevice.isConnected()` / `getBatteryLevel()` plus live
 * `ACTION_BATTERY_LEVEL_CHANGED` broadcasts and GATT/profile fallbacks so accessories work across
 * Android versions without crashing when `BLUETOOTH_CONNECT` is not granted.
 */
object BluetoothBattery {
    const val ACTION_BATTERY_LEVEL_CHANGED = "android.bluetooth.device.action.BATTERY_LEVEL_CHANGED"
    const val EXTRA_BATTERY_LEVEL = "android.bluetooth.device.extra.BATTERY_LEVEL"

    // Standard Bluetooth CoD constants (kept explicit so JVM unit tests run without Android stubs).
    const val MAJOR_COMPUTER = 0x0100
    const val MAJOR_PHONE = 0x0200
    const val MAJOR_AUDIO_VIDEO = 0x0400
    const val MAJOR_PERIPHERAL = 0x0500
    const val MAJOR_WEARABLE = 0x0700

    const val DEVICE_AUDIO_VIDEO_WEARABLE_HEADSET = 0x0404
    const val DEVICE_AUDIO_VIDEO_LOUDSPEAKER = 0x0414
    const val DEVICE_AUDIO_VIDEO_HEADPHONES = 0x0418
    const val DEVICE_WEARABLE_WRIST_WATCH = 0x0704
    const val DEVICE_PERIPHERAL_KEYBOARD = 0x0540
    const val DEVICE_PERIPHERAL_POINTING = 0x0580

    data class Accessory(
        val id: String,
        val name: String,
        val kind: String,
        val pct: Int,
        val charging: Boolean = false,
        val hardwareName: String = "",
        val address: String = "",
    )

    /** Live levels reported via ACTION_BATTERY_LEVEL_CHANGED, keyed by uppercase Bluetooth address. */
    private val liveLevels = ConcurrentHashMap<String, Int>()
    /** Addresses seen via ACTION_ACL_CONNECTED while this process is alive. */
    private val aclConnected = ConcurrentHashMap.newKeySet<String>()

    fun onBatteryLevelChanged(address: String?, level: Int) {
        val key = address?.trim()?.uppercase()?.takeIf { it.isNotEmpty() } ?: return
        if (level in 0..100) {
            liveLevels[key] = level
            aclConnected.add(key)
        } else {
            liveLevels.remove(key)
        }
    }

    fun onAclConnected(address: String?) {
        val key = address?.trim()?.uppercase()?.takeIf { it.isNotEmpty() } ?: return
        aclConnected.add(key)
    }

    fun onAclDisconnected(address: String?) {
        val key = address?.trim()?.uppercase()?.takeIf { it.isNotEmpty() } ?: return
        aclConnected.remove(key)
        liveLevels.remove(key)
    }

    fun clearLiveState() {
        liveLevels.clear()
        aclConnected.clear()
    }

    /**
     * Pure classifier mapping Bluetooth Class of Device + device name into protocol §14 `kind`.
     * Matches macOS native Batteries iconography: only AirPods use the stem-earbuds glyph; all
     * other Bluetooth headsets/buds use the headphones glyph.
     */
    fun classifyKind(majorClass: Int, deviceClass: Int, name: String): String {
        val lower = name.lowercase()
        if ("airpods" in lower) return "earbuds"
        if ("watch" in lower || "band" in lower || deviceClass == DEVICE_WEARABLE_WRIST_WATCH) return "watch"
        if ("speaker" in lower || deviceClass == DEVICE_AUDIO_VIDEO_LOUDSPEAKER) return "speaker"
        if ("keyboard" in lower || deviceClass == DEVICE_PERIPHERAL_KEYBOARD) return "keyboard"
        if ("mouse" in lower || "trackpad" in lower || deviceClass == DEVICE_PERIPHERAL_POINTING) return "mouse"
        if (
            "headphone" in lower || "headset" in lower || "buds" in lower ||
            "earbud" in lower || "pods" in lower || "realme" in lower ||
            "wh-" in lower || "wf-" in lower || "xm" in lower || "qc" in lower ||
            "bose" in lower || "sony" in lower || "jbl" in lower || "beats" in lower
        ) return "headphones"
        if (
            deviceClass == DEVICE_AUDIO_VIDEO_HEADPHONES ||
            deviceClass == DEVICE_AUDIO_VIDEO_WEARABLE_HEADSET
        ) return "headphones"
        if (majorClass == MAJOR_WEARABLE) return "watch"
        if (majorClass == MAJOR_AUDIO_VIDEO) return "headphones"
        return "accessory"
    }

    /** Normalizes a Bluetooth MAC address to lowercase colon-separated `xx:xx:xx:xx:xx:xx`, or empty if invalid. */
    fun normalizeAddress(raw: String?): String {
        val trimmed = raw?.trim().orEmpty()
        if (trimmed.isEmpty()) return ""
        val normalized = trimmed.replace('-', ':').lowercase()
        return if (MAC_REGEX.matches(normalized)) normalized else ""
    }

    private val MAC_REGEX = Regex("^[0-9a-f]{2}(:[0-9a-f]{2}){5}$")

    fun hasConnectPermission(ctx: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
            ContextCompat.checkSelfPermission(ctx, Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED

    /** Returns connected bonded Bluetooth accessories whose battery level (0..100) is known. */
    @SuppressLint("MissingPermission")
    fun readConnected(ctx: Context): List<Accessory> {
        val app = ctx.applicationContext
        if (!hasConnectPermission(app)) return emptyList()
        val bm = try {
            app.getSystemService(BluetoothManager::class.java)
        } catch (_: Throwable) { null } ?: return emptyList()
        val adapter = try { bm.adapter } catch (_: Throwable) { null } ?: return emptyList()
        val enabled = try { adapter.isEnabled } catch (_: Throwable) { false }
        if (!enabled) return emptyList()

        val bonded = try {
            adapter.bondedDevices.orEmpty()
        } catch (_: SecurityException) {
            return emptyList()
        } catch (_: Throwable) {
            return emptyList()
        }
        if (bonded.isEmpty()) return emptyList()

        val gattConnected = try {
            bm.getConnectedDevices(BluetoothProfile.GATT)
                .mapNotNull { it.address?.trim()?.uppercase() }
                .toSet()
        } catch (_: Throwable) { emptySet() }

        val headsetConnected = try {
            adapter.getProfileConnectionState(BluetoothProfile.HEADSET) == BluetoothProfile.STATE_CONNECTED
        } catch (_: Throwable) { false }

        val out = ArrayList<Accessory>()
        for (dev in bonded) {
            try {
                val rawAddr = dev.address?.trim().orEmpty()
                val addr = rawAddr.uppercase()
                val normalizedAddr = normalizeAddress(rawAddr)
                val hardwareName = try { dev.name?.trim().orEmpty() } catch (_: Throwable) { "" }
                val name = readDeviceName(dev, hardwareName)
                val btClass: BluetoothClass? = try { dev.bluetoothClass } catch (_: Throwable) { null }
                val major = btClass?.majorDeviceClass ?: 0
                val devClass = btClass?.deviceClass ?: 0

                // Paired computers/phones report their own battery via AirBridge; skip them here.
                if (major == MAJOR_COMPUTER || major == MAJOR_PHONE) continue
                if (CallAudioInfo.isComputer(name, addr)) continue

                if (!isDeviceConnected(dev, addr, gattConnected, headsetConnected, major)) continue

                val pct = readBatteryLevel(dev, addr) ?: continue
                val id = when {
                    normalizedAddr.isNotEmpty() -> "bt:$normalizedAddr"
                    addr.isNotEmpty() -> "bt:${addr.lowercase()}"
                    else -> "bt:${name.lowercase()}"
                }
                val kind = classifyKind(major, devClass, name).let { k ->
                    when {
                        hardwareName.isNotEmpty() && "airpods" in hardwareName.lowercase() -> "earbuds"
                        k == "accessory" && hardwareName.isNotEmpty() -> classifyKind(major, devClass, hardwareName)
                        else -> k
                    }
                }
                out.add(
                    Accessory(
                        id = id,
                        name = name,
                        kind = kind,
                        pct = pct,
                        charging = false,
                        hardwareName = hardwareName,
                        address = normalizedAddr,
                    ),
                )
            } catch (_: SecurityException) {
                return emptyList()
            } catch (_: Throwable) {
                // Skip individual device failures safely.
            }
        }
        return out.sortedWith(compareBy<Accessory> { it.name.lowercase() }.thenBy { it.id })
    }

    @SuppressLint("MissingPermission")
    private fun readDeviceName(dev: BluetoothDevice, hardwareName: String): String {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val alias = try { dev.alias?.trim() } catch (_: Throwable) { null }
            if (!alias.isNullOrEmpty()) return alias
        }
        return if (hardwareName.isNotEmpty()) hardwareName else "Bluetooth Device"
    }

    private fun isDeviceConnected(
        dev: BluetoothDevice,
        addrUpper: String,
        gattConnected: Set<String>,
        headsetConnected: Boolean,
        majorClass: Int,
    ): Boolean {
        val reflResult = try {
            val m = BluetoothDevice::class.java.getMethod("isConnected")
            m.invoke(dev) as? Boolean
        } catch (_: Throwable) {
            null
        }
        if (reflResult == true) return true
        if (addrUpper.isNotEmpty() && addrUpper in gattConnected) return true
        if (reflResult == null && addrUpper.isNotEmpty()) {
            if (addrUpper in aclConnected) return true
            if (headsetConnected && majorClass == MAJOR_AUDIO_VIDEO && liveLevels.containsKey(addrUpper)) return true
        }
        return false
    }

    private fun readBatteryLevel(dev: BluetoothDevice, addrUpper: String): Int? {
        val live = if (addrUpper.isNotEmpty()) liveLevels[addrUpper] else null
        if (live != null && live in 0..100) return live
        val refl = try {
            val m = BluetoothDevice::class.java.getMethod("getBatteryLevel")
            m.invoke(dev) as? Int
        } catch (_: Throwable) {
            null
        }
        return refl?.takeIf { it in 0..100 }
    }

    fun toJsonArray(accessories: List<Accessory>): JSONArray {
        val arr = JSONArray()
        for (a in accessories) {
            arr.put(
                JSONObject()
                    .put("id", a.id)
                    .put("name", a.name)
                    .put("kind", a.kind)
                    .put("pct", a.pct.coerceIn(0, 100))
                    .put("charging", a.charging),
            )
        }
        return arr
    }
}
