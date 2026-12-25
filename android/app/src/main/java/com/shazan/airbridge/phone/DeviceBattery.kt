package com.shazan.airbridge.phone

import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import androidx.core.content.ContextCompat
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.PeerInfo
import org.json.JSONObject

/**
 * Tells connected computers how full this phone's battery (and connected Bluetooth accessories) are,
 * so paired devices can list them in their Batteries widget. Sends `dev_battery` (`pct` 0..100,
 * `charging`, optional `accessories`) only to peers that advertise [CAP_SINK], when the level,
 * charging state, or accessories change, and once when a peer connects.
 */
object DeviceBattery {
    private const val TAG = "AirBridge.Battery"
    const val CAP_SINK = "battery_sink"
    const val TYPE = "dev_battery"

    private val worker: Handler by lazy { Handler(HandlerThread("device-battery").apply { start() }.looper) }
    private lateinit var app: Context
    private var receiver: BroadcastReceiver? = null
    private var btReceiver: BroadcastReceiver? = null
    private var last: Level? = null
    private var lastAccessories: List<BluetoothBattery.Accessory> = emptyList()

    private val btRecheck = Runnable { onAccessoriesChanged() }

    data class Level(val pct: Int, val charging: Boolean)

    fun init(ctx: Context) {
        app = ctx.applicationContext
        worker.post { register() }
    }

    private fun register() {
        if (receiver == null) {
            val r = object : BroadcastReceiver() {
                override fun onReceive(c: Context?, i: Intent?) { i?.let { worker.post { onChanged(read(it)) } } }
            }
            try {
                val sticky = ContextCompat.registerReceiver(app, r, IntentFilter(Intent.ACTION_BATTERY_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED)
                receiver = r
                sticky?.let { last = read(it) }
            } catch (t: Throwable) { Log.w(TAG, "receiver", t) }
        }
        if (btReceiver == null) {
            val br = object : BroadcastReceiver() {
                override fun onReceive(c: Context?, i: Intent?) {
                    val intent = i ?: return
                    worker.post { onBluetoothEvent(intent) }
                }
            }
            try {
                val filter = IntentFilter().apply {
                    addAction(BluetoothBattery.ACTION_BATTERY_LEVEL_CHANGED)
                    addAction(BluetoothDevice.ACTION_ACL_CONNECTED)
                    addAction(BluetoothDevice.ACTION_ACL_DISCONNECTED)
                    addAction(BluetoothAdapter.ACTION_STATE_CHANGED)
                }
                ContextCompat.registerReceiver(app, br, filter, ContextCompat.RECEIVER_EXPORTED)
                btReceiver = br
            } catch (t: Throwable) { Log.w(TAG, "btReceiver", t) }
        }
    }

    @Suppress("DEPRECATION")
    private fun extraDevice(i: Intent): BluetoothDevice? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            i.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE, BluetoothDevice::class.java)
        } else {
            i.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE)
        }

    private fun onBluetoothEvent(i: Intent) {
        when (i.action) {
            BluetoothBattery.ACTION_BATTERY_LEVEL_CHANGED -> {
                val dev = extraDevice(i)
                val level = i.getIntExtra(BluetoothBattery.EXTRA_BATTERY_LEVEL, -1)
                BluetoothBattery.onBatteryLevelChanged(dev?.address, level)
                onAccessoriesChanged()
            }
            BluetoothDevice.ACTION_ACL_CONNECTED -> {
                val dev = extraDevice(i)
                BluetoothBattery.onAclConnected(dev?.address)
                onAccessoriesChanged()
                // Battery level over HFP/BAS often arrives shortly after ACL connect.
                worker.removeCallbacks(btRecheck)
                worker.postDelayed(btRecheck, 1200L)
            }
            BluetoothDevice.ACTION_ACL_DISCONNECTED -> {
                val dev = extraDevice(i)
                BluetoothBattery.onAclDisconnected(dev?.address)
                onAccessoriesChanged()
            }
            BluetoothAdapter.ACTION_STATE_CHANGED -> {
                val state = i.getIntExtra(BluetoothAdapter.EXTRA_STATE, BluetoothAdapter.ERROR)
                if (state == BluetoothAdapter.STATE_OFF || state == BluetoothAdapter.STATE_TURNING_OFF) {
                    BluetoothBattery.clearLiveState()
                    onAccessoriesChanged()
                }
            }
        }
    }

    /** What the battery broadcast says, or null when it carries no usable level. */
    fun read(i: Intent): Level? {
        val level = i.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = i.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
        if (level < 0 || scale <= 0) return null
        val status = i.getIntExtra(BatteryManager.EXTRA_STATUS, BatteryManager.BATTERY_STATUS_UNKNOWN)
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING
        return Level((level * 100f / scale).toInt().coerceIn(0, 100), charging)
    }

    private fun onChanged(now: Level?) {
        val accessories = BluetoothBattery.readConnected(app)
        if (now == null) return
        if (now == last && accessories == lastAccessories) return // the broadcast also fires for voltage and temperature
        last = now
        lastAccessories = accessories
        sinks().forEach { send(it.id, now, accessories) }
        com.shazan.airbridge.widget.AirBridgeWidgets.refreshBattery(app)
    }

    private fun onAccessoriesChanged() {
        val accessories = BluetoothBattery.readConnected(app)
        if (accessories == lastAccessories) return
        lastAccessories = accessories
        val level = last ?: app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))?.let { read(it) }
        if (level != null) {
            last = level
            sinks().forEach { send(it.id, level, accessories) }
        }
        com.shazan.airbridge.widget.AirBridgeWidgets.refreshBattery(app)
    }

    /** A computer finished connecting: it gets the current level and accessories at once. */
    fun onPeerReady(peerId: String) = worker.post {
        if (ConnectionHub.readySession(peerId)?.info()?.caps?.contains(CAP_SINK) != true) return@post
        val now = last ?: app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))?.let { read(it) } ?: return@post
        val accessories = BluetoothBattery.readConnected(app)
        last = now
        lastAccessories = accessories
        send(peerId, now, accessories)
    }

    private fun sinks(): List<PeerInfo> = ConnectionHub.peers().filter { CAP_SINK in it.caps }

    private fun send(peerId: String, l: Level, accessories: List<BluetoothBattery.Accessory>) {
        try { ConnectionHub.send(peerId, message(l, accessories)) } catch (t: Throwable) { Log.w(TAG, "send", t) }
    }

    fun message(l: Level, accessories: List<BluetoothBattery.Accessory> = emptyList()): JSONObject =
        JSONObject()
            .put("t", TYPE)
            .put("pct", l.pct)
            .put("charging", l.charging)
            .apply {
                if (accessories.isNotEmpty()) put("accessories", BluetoothBattery.toJsonArray(accessories))
            }
}
