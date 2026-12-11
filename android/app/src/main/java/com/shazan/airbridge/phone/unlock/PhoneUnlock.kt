package com.shazan.airbridge.phone.unlock

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Handler
import android.os.HandlerThread
import android.os.PowerManager
import android.util.Log
import androidx.core.content.ContextCompat
import com.shazan.airbridge.connection.ConnectionHub
import org.json.JSONObject

/**
 * §16 Unlock with a computer's fingerprint. A computer that has just checked its owner's fingerprint (Touch ID)
 * asks the phone to open; the phone opens only the way Android itself allows without a PIN: when its lock screen
 * is already *trusted* (Extend Unlock / Smart Lock keeps it so while the computer is connected over Bluetooth as
 * a trusted device). Then the lock screen goes away as if swiped. AirBridge never stores or types a PIN: a phone
 * that needs its PIN says so and shows nothing.
 *
 * The user turns this on in Settings (off by default).
 */
object PhoneUnlock {
    private const val TAG = "AirBridge.Unlock"
    /** `hello.caps`: we take `unlock_request` and send `unlock_state`. */
    const val CAP = "unlock_target"
    /** A computer that sends `unlock_request` only after its owner's fingerprint was checked. */
    const val CAP_SOURCE = "unlock_source"
    const val PREF = "UNLOCK_FROM_COMPUTER"

    private val worker: Handler by lazy { Handler(HandlerThread("phone-unlock").apply { start() }.looper) }
    private lateinit var app: Context
    private val lastSent = HashMap<String, String>()
    @Volatile private var pending: Pending? = null

    private class Pending(val peerId: String, val id: String)

    /** What the lock screen looks like right now. */
    data class Lock(val screenOn: Boolean, val keyguard: Boolean, val needsCredential: Boolean)

    /** The answer to one request, before anything is started. */
    enum class Plan(val reason: String?) {
        OPEN(null),          // trusted lock screen: dismiss it
        ALREADY_OPEN(null),  // nothing to do
        NOT_ALLOWED("not_allowed"),
        NEEDS_PIN("needs_pin"),
    }

    /** Pure rule (tests): never show a PIN pad for a computer, never act while switched off. */
    fun plan(allowed: Boolean, l: Lock): Plan = when {
        !allowed -> Plan.NOT_ALLOWED
        l.screenOn && !l.keyguard -> Plan.ALREADY_OPEN
        l.needsCredential -> Plan.NEEDS_PIN
        else -> Plan.OPEN
    }

    /** `unlock_state` for a computer: is there a lock screen, and could it go without a PIN. */
    fun stateMessage(allowed: Boolean, l: Lock, btName: String? = null): JSONObject = JSONObject().put("t", "unlock_state")
        .put("locked", l.keyguard || !l.screenOn)
        .put("trusted", !l.needsCredential)
        .put("allowed", allowed)
        .apply { if (allowed && !btName.isNullOrBlank()) put("bt_name", btName.take(100)) }

    /** This phone's Bluetooth name, so the computer can keep its trusted-device link up (needs BLUETOOTH_CONNECT). */
    private fun btName(): String? = try {
        app.getSystemService(android.bluetooth.BluetoothManager::class.java)?.adapter?.name
    } catch (_: Throwable) { null }

    fun init(ctx: Context) {
        app = ctx.applicationContext
        worker.post {
            val r = object : BroadcastReceiver() {
                override fun onReceive(c: Context?, i: Intent?) { worker.post { pushAll() } }
            }
            val f = IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_ON); addAction(Intent.ACTION_SCREEN_OFF); addAction(Intent.ACTION_USER_PRESENT)
            }
            try { ContextCompat.registerReceiver(app, r, f, ContextCompat.RECEIVER_NOT_EXPORTED) } catch (t: Throwable) { Log.w(TAG, "receiver", t) }
            worker.post(poll)
        }
    }

    /** Trust comes and goes without a broadcast (the trusted device connects, Extend Unlock times out). */
    private val poll = object : Runnable {
        override fun run() {
            if (sources().isNotEmpty()) pushAll()
            worker.postDelayed(this, 3_000)
        }
    }

    fun allowed(ctx: Context = app): Boolean = ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE).getBoolean(PREF, false)

    fun setAllowed(ctx: Context, on: Boolean) {
        ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE).edit().putBoolean(PREF, on).apply()
        if (::app.isInitialized) worker.post { pushAll() }
    }

    fun read(ctx: Context = app): Lock {
        val km = ctx.getSystemService(KeyguardManager::class.java)
        val pm = ctx.getSystemService(PowerManager::class.java)
        return Lock(
            screenOn = pm?.isInteractive ?: true,
            keyguard = km?.isKeyguardLocked ?: false,
            needsCredential = km?.isDeviceLocked ?: true,
        )
    }

    private fun sources() = ConnectionHub.peers().filter { CAP_SOURCE in it.caps }

    fun onPeerReady(peerId: String) = worker.post {
        lastSent.remove(peerId)
        if (ConnectionHub.readySession(peerId)?.info()?.caps?.contains(CAP_SOURCE) == true) push(peerId)
    }

    fun onPeerGone(peerId: String) = worker.post { lastSent.remove(peerId) }

    private fun pushAll() = sources().forEach { push(it.id) }

    private fun push(peerId: String) {
        val m = stateMessage(allowed(), read(), btName())
        val key = m.toString()
        if (lastSent[peerId] == key) return
        lastSent[peerId] = key
        Log.i(TAG, "unlock_state to $peerId: $key")
        try { ConnectionHub.send(peerId, m) } catch (t: Throwable) { Log.w(TAG, "send", t) }
    }

    fun onMessage(peerId: String, m: JSONObject) {
        if (m.optString("t") != "unlock_request") return
        val id = m.optString("id").take(64)
        worker.post { handle(peerId, id) }
    }

    private fun handle(peerId: String, id: String) {
        val p = plan(allowed(), read())
        Log.i(TAG, "unlock_request from $peerId: $p")
        when (p) {
            Plan.ALREADY_OPEN -> result(peerId, id, true, null)
            Plan.NOT_ALLOWED, Plan.NEEDS_PIN -> result(peerId, id, false, p.reason)
            Plan.OPEN -> {
                pending = Pending(peerId, id)
                try {
                    app.startActivity(Intent(app, UnlockActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION))
                } catch (t: Throwable) {
                    Log.w(TAG, "start", t)
                    finish(false, "failed")
                }
                // The activity reports back; if Android never lets it run, don't leave the computer waiting.
                worker.postDelayed({ if (pending?.id == id) finish(false, "failed") }, 6_000)
            }
        }
    }

    /** From [UnlockActivity]: the lock screen went away (or didn't). */
    fun finish(ok: Boolean, reason: String?) {
        val p = pending ?: return
        pending = null
        result(p.peerId, p.id, ok, reason)
        if (::app.isInitialized) worker.postDelayed({ pushAll() }, 300)
    }

    private fun result(peerId: String, id: String, ok: Boolean, reason: String?) {
        val m = JSONObject().put("t", "unlock_result").put("id", id).put("ok", ok)
        if (reason != null) m.put("reason", reason)
        try { ConnectionHub.send(peerId, m) } catch (t: Throwable) { Log.w(TAG, "result", t) }
    }
}
