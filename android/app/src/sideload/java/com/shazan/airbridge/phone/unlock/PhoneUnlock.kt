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
 * asks the phone to open; the phone replays the lock credential the user enrolled in AirBridge ([UnlockVault])
 * onto the real lock screen (or an app lock) as genuine touch, through the accessibility services
 * ([UnlockDriver]). The credential never leaves the phone and is never handed to the computer - the computer only
 * says "my owner's fingerprint checked out, open up".
 *
 * Off by default; the user turns it on and enrols their lock in Settings. Sideloaded build only.
 */
object PhoneUnlock {
    private const val TAG = "AirBridge.Unlock"
    /** `hello.caps`: we take `unlock_request` and send `unlock_state`. */
    const val CAP = "unlock_target"
    /** Caps this build advertises. The sideloaded build offers the unlock target; the Play build's stub offers none. */
    val caps = listOf(CAP)
    /** A computer that sends `unlock_request` only after its owner's fingerprint was checked. */
    const val CAP_SOURCE = "unlock_source"
    const val PREF = "UNLOCK_FROM_COMPUTER"
    private const val PIN_PREFS = "AirBridgeUnlockPins"
    private const val SCREEN_OFF_LOCK_DELAY_MS = 6_000L
    private const val CROSS_RECHECK_1_MS = 300L
    private const val CROSS_RECHECK_2_MS = 850L

    private val worker: Handler by lazy { Handler(HandlerThread("phone-unlock").apply { start() }.looper) }
    private lateinit var app: Context
    private val lastSent = HashMap<String, String>()
    private val crossPushes = HashMap<String, List<Runnable>>()
    private val screenOffRecheck = Runnable { pushAll() }
    private var activeNonce: String? = null

    /** What the lock screen looks like right now. */
    data class Lock(val screenOn: Boolean, val keyguard: Boolean, val needsCredential: Boolean)

    /** The answer to one request, before anything is started. */
    enum class Plan(val reason: String?) {
        OPEN(null),                     // a credential (or a swipe) can open it
        ALREADY_OPEN("already_open"),
        NOT_ALLOWED("not_allowed"),
        NEEDS_ENROLL("needs_enroll"),   // secure lock, but the user hasn't enrolled their lock in AirBridge yet
    }

    /** Pure rule (tests): a secure lock opens only when the user has enrolled a credential here. */
    fun plan(allowed: Boolean, enrolled: Boolean, l: Lock): Plan = when {
        !allowed -> Plan.NOT_ALLOWED
        l.screenOn && !l.keyguard -> Plan.ALREADY_OPEN
        l.needsCredential && !enrolled -> Plan.NEEDS_ENROLL
        else -> Plan.OPEN
    }

    /**
     * `unlock_state` for a computer: is there something to open (the phone's own lock screen OR an app lock in
     * front), and is the phone set up to open it. The computer uses `locked` to offer Touch ID (incl. on an
     * edge-cross) and `ready` to know a credential is enrolled for whatever is locked right now.
     */
    fun stateMessage(
        allowed: Boolean,
        hasScreen: Boolean,
        hasApps: Boolean,
        appLock: Boolean,
        l: Lock,
        btName: String? = null,
        nonce: String? = null,
    ): JSONObject {
        val deviceLocked = l.keyguard || !l.screenOn
        val locked = deviceLocked || appLock
        val enrolled = if (deviceLocked) hasScreen else if (appLock) hasApps else (hasScreen || hasApps)
        val ready = allowed && when {
            l.keyguard && l.needsCredential -> hasScreen
            deviceLocked -> true           // swipe-only / just asleep
            appLock -> hasApps
            else -> true                   // nothing locked
        }
        // Which lock it is, so a computer whose cursor is on this phone can offer to open an app lock the moment it comes up,
        // without the cursor leaving and crossing again; a screen that only went dark is not something to open right away.
        val what = when { !l.screenOn -> "off"; l.keyguard -> "screen"; appLock -> "app"; else -> null }
        return JSONObject().put("t", "unlock_state")
            .put("locked", locked).put("allowed", allowed).put("enrolled", enrolled).put("ready", ready)
            .apply { if (what != null) put("what", what) }
            .apply { if (locked && !nonce.isNullOrEmpty()) put("nonce", nonce) }
            .apply { if (allowed && !btName.isNullOrBlank()) put("bt_name", btName.take(100)) }
    }

    private fun btName(): String? = try {
        app.getSystemService(android.bluetooth.BluetoothManager::class.java)?.adapter?.name
    } catch (_: Throwable) { null }

    fun init(ctx: Context) {
        app = ctx.applicationContext
        worker.post {
            val r = object : BroadcastReceiver() {
                override fun onReceive(c: Context?, i: Intent?) {
                    when (i?.action) {
                        Intent.ACTION_SCREEN_OFF -> worker.post {
                            pushAll()
                            // Android's default 5 s "Lock after screen timeout" engages keyguard without a broadcast.
                            worker.removeCallbacks(screenOffRecheck)
                            worker.postDelayed(screenOffRecheck, SCREEN_OFF_LOCK_DELAY_MS)
                        }
                        Intent.ACTION_SCREEN_ON, Intent.ACTION_USER_PRESENT -> worker.post {
                            worker.removeCallbacks(screenOffRecheck)
                            pushAll()
                        }
                        else -> worker.post { pushAll() }
                    }
                }
            }
            val f = IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_ON); addAction(Intent.ACTION_SCREEN_OFF); addAction(Intent.ACTION_USER_PRESENT)
            }
            try { ContextCompat.registerReceiver(app, r, f, ContextCompat.RECEIVER_NOT_EXPORTED) } catch (t: Throwable) { Log.w(TAG, "receiver", t) }
            worker.post(poll)
        }
    }

    /** Lock state changes without a broadcast (screen timeout vs. secure timeout differ); poll while a computer listens. */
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

    private fun hasScreen(): Boolean = ::app.isInitialized && UnlockVault.has(app, UnlockVault.Slot.SCREEN)
    private fun hasApps(): Boolean = ::app.isInitialized && UnlockVault.has(app, UnlockVault.Slot.APPS)

    private fun sources() = ConnectionHub.peers().filter { CAP_SOURCE in it.caps }

    private fun isSource(peerId: String): Boolean =
        ConnectionHub.readySession(peerId)?.info()?.caps?.contains(CAP_SOURCE) == true

    private fun pushToPeer(peerId: String, force: Boolean) {
        val l = read()
        val appLock = AppLockWatch.inFront()
        syncNonce(l.keyguard || !l.screenOn || appLock)
        if (force) lastSent.remove(peerId)
        push(peerId, l, appLock)
    }

    /**
     * A computer's cursor just crossed onto this phone (possibly waking a dark, locked screen).
     * Push the current `unlock_state` right away and re-check shortly after so the moment
     * [WakeActivity] lights the lock screen (`what="screen"`, fresh `nonce`) reaches the peer
     * immediately on the first crossing.
     */
    fun onCrossedIn(peerId: String) {
        if (!::app.isInitialized) return
        worker.post {
            crossPushes.remove(peerId)?.forEach { worker.removeCallbacks(it) }
            if (!isSource(peerId)) return@post
            pushToPeer(peerId, force = true)
            val r1 = Runnable { if (isSource(peerId)) pushToPeer(peerId, force = false) }
            val r2 = Runnable {
                crossPushes.remove(peerId)
                if (isSource(peerId)) pushToPeer(peerId, force = false)
            }
            crossPushes[peerId] = listOf(r1, r2)
            worker.postDelayed(r1, CROSS_RECHECK_1_MS)
            worker.postDelayed(r2, CROSS_RECHECK_2_MS)
        }
    }

    fun onPeerReady(peerId: String) = worker.post {
        lastSent.remove(peerId)
        if (isSource(peerId)) pushToPeer(peerId, force = false)
    }

    fun onPeerGone(peerId: String) = worker.post {
        crossPushes.remove(peerId)?.forEach { worker.removeCallbacks(it) }
        lastSent.remove(peerId)
    }

    /** Forget any pinned Secure Enclave key when a peer is unpaired or forgotten (§16). */
    fun onPeerForgotten(peerId: String) {
        if (!::app.isInitialized) return
        worker.post {
            crossPushes.remove(peerId)?.forEach { worker.removeCallbacks(it) }
            lastSent.remove(peerId)
            pinPrefs().edit().remove(peerId).apply()
        }
    }

    /** Call when the user enrols or clears a lock, so a listening computer learns it can open the phone now. */
    fun onEnrollmentChanged() {
        if (!::app.isInitialized) return
        worker.post {
            pinPrefs().edit().clear().apply()
            lastSent.clear()
            pushAll()
        }
    }

    private fun pinPrefs() = app.getSharedPreferences(PIN_PREFS, Context.MODE_PRIVATE)
    private fun pinnedKey(peerId: String): String? = pinPrefs().getString(peerId, null)
    private fun setPinnedKey(peerId: String, pkB64: String) { pinPrefs().edit().putString(peerId, pkB64).apply() }

    private fun syncNonce(locked: Boolean) {
        if (locked) {
            if (activeNonce == null) activeNonce = UnlockProof.generateNonce()
        } else {
            activeNonce = null
        }
    }

    private fun rotateNonce(l: Lock, appLock: Boolean) {
        val locked = l.keyguard || !l.screenOn || appLock
        activeNonce = if (locked) UnlockProof.generateNonce() else null
    }

    private fun pushAll() {
        val l = read()
        val appLock = AppLockWatch.inFront()
        syncNonce(l.keyguard || !l.screenOn || appLock)
        sources().forEach { push(it.id, l, appLock) }
    }

    private fun push(peerId: String, l: Lock, appLock: Boolean) {
        val m = stateMessage(allowed(), hasScreen(), hasApps(), appLock, l, btName(), activeNonce)
        val key = m.toString()
        if (lastSent[peerId] == key) return
        lastSent[peerId] = key
        Log.i(TAG, "unlock_state to $peerId: $key")
        try { ConnectionHub.send(peerId, m) } catch (t: Throwable) { Log.w(TAG, "send", t) }
    }

    fun onMessage(peerId: String, m: JSONObject) {
        if (m.optString("t") != "unlock_request") return
        val id = m.optString("id").take(64)
        val pk = if (m.isNull("pk")) null else m.optString("pk", "").trim().ifEmpty { null }
        val sig = if (m.isNull("sig")) null else m.optString("sig", "").trim().ifEmpty { null }
        worker.post { handle(peerId, id, pk, sig) }
    }

    /**
     * The phone decides what to open from what's on screen - the computer never says which. The phone's own lock
     * screen takes priority (if it's up); otherwise an app lock in front; otherwise there's nothing to do.
     */
    private fun handle(peerId: String, id: String, pk: String?, sig: String?) {
        val l = read()
        val appLock = AppLockWatch.inFront()
        val p = plan(allowed(), hasScreen(), l)
        val nonce = activeNonce
        // Rotate nonce immediately after every unlock_request so a proof can never be replayed.
        rotateNonce(l, appLock)

        Log.i(TAG, "unlock_request from $peerId: $p appLock=$appLock signed=${pk != null || sig != null}")
        if (p == Plan.NOT_ALLOWED) {
            pushAll()
            result(peerId, id, false, "not_allowed")
            return
        }
        if (p == Plan.ALREADY_OPEN && !appLock) {
            pushAll()
            result(peerId, id, true, "already_open")
            return
        }

        when (val check = UnlockProof.checkRequest(pk, sig, id, nonce, pinnedKey(peerId))) {
            is UnlockProof.Check.Reject -> {
                Log.w(TAG, "unlock_request from $peerId rejected: ${check.detail}")
                pushAll()
                result(peerId, id, false, "bad_proof")
                return
            }
            is UnlockProof.Check.Allow -> {
                if (check.newPin != null) {
                    setPinnedKey(peerId, check.newPin)
                    Log.i(TAG, "pinned Secure Enclave unlock key for $peerId")
                }
            }
        }

        val cb: (UnlockDriver.Result) -> Unit = { r ->
            worker.post {
                if (!r.ok) pushAll()
                result(peerId, id, r.ok, r.reason)
                schedulePush()
            }
        }
        when (p) {
            Plan.NOT_ALLOWED -> result(peerId, id, false, "not_allowed")
            Plan.NEEDS_ENROLL -> {
                pushAll()
                result(peerId, id, false, "needs_enroll")
            }
            Plan.OPEN -> {
                val cred = UnlockVault.get(app, UnlockVault.Slot.SCREEN)
                if (cred == null) UnlockDriver.swipeDismiss(app, cb)  // non-secure, swipe-only keyguard
                else UnlockDriver.openLockScreen(app, cred, cb)
            }
            Plan.ALREADY_OPEN -> {
                // device is open: an app lock is in front.
                val cred = UnlockVault.get(app, UnlockVault.Slot.APPS)
                if (cred == null) {
                    pushAll()
                    result(peerId, id, false, "needs_enroll_app")
                } else {
                    UnlockDriver.openAppLock(app, cred) { r ->
                        worker.post {
                            if (!r.ok) pushAll()
                            result(peerId, id, r.ok, r.reason)
                            AppLockWatch.clear()
                            schedulePush()
                        }
                    }
                }
            }
        }
    }

    private fun schedulePush() = worker.postDelayed({ pushAll() }, 300)

    /** An app lock came forward or went away: tell the computers now, not at the next 3 s look. */
    fun frontChanged() { if (::app.isInitialized) worker.postDelayed({ pushAll() }, 150) }

    private fun result(peerId: String, id: String, ok: Boolean, reason: String?) {
        val m = JSONObject().put("t", "unlock_result").put("id", id).put("ok", ok)
        if (reason != null) m.put("reason", reason)
        Log.i(TAG, "unlock_result to $peerId: ok=$ok reason=$reason")
        try { ConnectionHub.send(peerId, m) } catch (t: Throwable) { Log.w(TAG, "result", t) }
    }
}
