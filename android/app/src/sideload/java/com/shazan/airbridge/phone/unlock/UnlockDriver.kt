package com.shazan.airbridge.phone.unlock

import android.app.KeyguardManager
import android.content.Context
import android.graphics.Rect
import android.os.PowerManager
import android.util.Log
import com.shazan.airbridge.control.accessibility.ControlAccessibilityService
import com.shazan.airbridge.control.accessibility.TypingAccessibilityService
import com.shazan.airbridge.control.accessibility.clickByText
import com.shazan.airbridge.control.accessibility.inspectBouncer
import com.shazan.airbridge.control.accessibility.typeCredential
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume
import kotlin.math.abs
import kotlin.math.max

/**
 * §16: replays an enrolled lock credential onto the real lock screen (or an app lock) as genuine touch, through
 * the accessibility services, after a computer has checked the owner's fingerprint. This is the mechanism proven
 * on the vivo V2404: an accessibility gesture reaches the keyguard where injected `input` events do not - a
 * swipe-up reveals the bouncer, and a stroke through the pattern's dots unlocks it.
 *
 * Nothing here holds a credential longer than the one unlock; the credential comes from [UnlockVault] and the
 * dot/key geometry is read live from the window tree ([TypingAccessibilityService.inspectBouncer]) so it is not
 * tied to one screen size.
 */
object UnlockDriver {
    private const val TAG = "AirBridge.Unlock"
    private val scope = CoroutineScope(Dispatchers.Main)

    /** What happened, in words the computer and the UI can show. */
    data class Result(val ok: Boolean, val reason: String)

    /** Open the phone's own lock screen with [cred]. [onResult] runs on a background-safe thread (posted). */
    fun openLockScreen(ctx: Context, cred: UnlockVault.Cred, onResult: (Result) -> Unit) {
        scope.launch {
            val r = try { run(ctx.applicationContext, cred, appLock = false) } catch (t: Throwable) {
                Log.w(TAG, "openLockScreen", t); Result(false, "failed")
            }
            onResult(r)
        }
    }

    /** A non-secure (swipe-only) keyguard: wake and swipe it away, no credential. */
    fun swipeDismiss(ctx: Context, onResult: (Result) -> Unit) {
        val app = ctx.applicationContext
        scope.launch {
            val r = try {
                val km = app.getSystemService(KeyguardManager::class.java)
                wake(app); delay(400)
                if (km != null && !km.isKeyguardLocked) Result(true, "already_open")
                else {
                    var tries = 0
                    while (km?.isKeyguardLocked != false && tries < 4) { swipeUp(app); delay(500); tries++ }
                    if (km?.isKeyguardLocked == false) Result(true, "ok") else Result(false, "rejected")
                }
            } catch (t: Throwable) { Log.w(TAG, "swipeDismiss", t); Result(false, "failed") }
            onResult(r)
        }
    }

    /** Open an app lock (a vivo/Funtouch App Lock screen already in front) with [cred]. */
    fun openAppLock(ctx: Context, cred: UnlockVault.Cred, onResult: (Result) -> Unit) {
        scope.launch {
            val r = try { run(ctx.applicationContext, cred, appLock = true) } catch (t: Throwable) {
                Log.w(TAG, "openAppLock", t); Result(false, "failed")
            }
            onResult(r)
        }
    }

    private suspend fun run(app: Context, cred: UnlockVault.Cred, appLock: Boolean): Result {
        if (!ControlAccessibilityService.isRunning) return Result(false, "service_off")
        val km = app.getSystemService(KeyguardManager::class.java)

        if (!appLock) {
            wake(app)
            delay(400)
            if (km != null && !km.isKeyguardLocked) return Result(true, "already_open")
            // Bring up the credential bouncer (the clock face hides it); accessibility swipe-up works where adb cannot.
            // Swipe ONLY while no grid is present: a swipe-up whose touch-down lands before the grid exists is
            // harmless (the pattern view never gets a DOWN), but a swipe onto a live grid draws a wrong pattern.
            var tries = 0
            while (!bouncerReady() && tries < 4) { swipeUp(app); delay(650); tries++ }
            Log.i(TAG, "reveal swipes=$tries")
        }

        var learnedSwitch: String? = null
        if (appLock) {
            // An app lock (e.g. vivo App Lock) opens on its face/fingerprint sub-screen; switch to the credential
            // entry first if there's no keypad/field yet ("Use password"/"Use PIN"). Uses the per-device learned
            // labels first, then the broad defaults (UnlockProfile).
            val b0 = inspect()
            if (b0 == null || (b0.digitKeys.size < 8 && !b0.hasTextField)) {
                learnedSwitch = TypingAccessibilityService.instance?.clickByText(UnlockProfile.switchTexts(app))
                delay(900)
            }
        }

        val b = inspect()
        val ok = when (cred.kind) {
            UnlockVault.Kind.PATTERN -> {
                val grid = b?.patternGrid ?: estimateGrid(app)
                replayPattern(cred.pattern, grid)
            }
            UnlockVault.Kind.PIN -> {
                if (b != null && b.digitKeys.size >= 8) replayPinKeys(cred.secret, b.digitKeys)
                else typeAndConfirm(cred.secret)
            }
            UnlockVault.Kind.PASSWORD -> typeAndConfirm(cred.secret)
        }
        if (!ok) return Result(false, "replay_failed")

        // Give the lock a moment to accept and dismiss.
        delay(if (appLock) 500 else 700)
        if (appLock) {
            // Learn this phone's app-lock host + switch label so detection and future unlocks are reliable here.
            UnlockProfile.learnApp(app, b?.pkg, learnedSwitch)
            // App locks dismiss to the app; the keyguard is irrelevant. Treat a completed replay as done.
            return Result(true, "ok")
        }
        val stillLocked = km?.isKeyguardLocked ?: true
        return if (!stillLocked) Result(true, "ok") else Result(false, "rejected")
    }

    // --- steps ---

    private fun wake(app: Context) {
        try {
            val pm = app.getSystemService(PowerManager::class.java) ?: return
            if (pm.isInteractive) return
            @Suppress("DEPRECATION")
            val wl = pm.newWakeLock(
                PowerManager.FULL_WAKE_LOCK or PowerManager.ACQUIRE_CAUSES_WAKEUP or PowerManager.ON_AFTER_RELEASE,
                "airbridge:unlock"
            )
            wl.acquire(3_000)
            try { wl.release() } catch (_: Throwable) {}
        } catch (t: Throwable) { Log.w(TAG, "wake", t) }
    }

    private suspend fun swipeUp(app: Context) {
        val (w, h) = screen(app)
        strokeAwait(listOf(w * 0.5f to h * 0.84f, w * 0.5f to h * 0.58f, w * 0.5f to h * 0.3f), 250)
    }

    /** A credential view is up and ready to take input. */
    private fun bouncerReady(): Boolean {
        val b = inspect() ?: return false
        return b.present
    }

    private fun inspect(): com.shazan.airbridge.control.accessibility.Bouncer? =
        if (TypingAccessibilityService.isRunning) TypingAccessibilityService.instance?.inspectBouncer() else null

    private suspend fun replayPattern(seq: List<Int>, grid: Rect): Boolean {
        if (seq.size < 4) return false
        val pts = seq.map { dotCentre(it, grid) }
        val dur = max(700L, (pts.size - 1) * 180L)
        return strokeAwait(pts, dur)
    }

    private suspend fun replayPinKeys(digits: String, keys: Map<String, Rect>): Boolean {
        for (d in digits) {
            val r = keys[d.toString()] ?: return false
            if (!tapAwait(r.exactCenterX(), r.exactCenterY())) return false
            delay(120)
        }
        return true
    }

    private fun typeAndConfirm(secret: String): Boolean {
        val svc = TypingAccessibilityService.instance ?: return false
        if (!svc.typeCredential(secret)) return false
        // Most PIN/password fields auto-submit at the right length; an Enter via the IME covers the rest.
        return true
    }

    // --- geometry ---

    /** Dot 1..9 centre inside [grid] (3×3, centres at the 1/6, 1/2, 5/6 fractions). */
    private fun dotCentre(dot: Int, g: Rect): Pair<Float, Float> {
        val i = (dot - 1).coerceIn(0, 8)
        val col = i % 3; val row = i / 3
        val x = g.left + g.width() * (col * 2 + 1) / 6f
        val y = g.top + g.height() * (row * 2 + 1) / 6f
        return x to y
    }

    /** Fallback when the screen-reading service is off: the Funtouch pattern grid sits centred, ~82% wide,
     *  from ~36% to ~73% of the height. Used only if a live read fails. */
    private fun estimateGrid(app: Context): Rect {
        val (w, h) = screen(app)
        val side = (w * 0.82f).toInt()
        val left = (w - side) / 2
        val top = (h * 0.36f).toInt()
        return Rect(left, top, left + side, top + side)
    }

    private fun screen(app: Context): Pair<Int, Int> {
        val m = app.resources.displayMetrics
        return m.widthPixels to m.heightPixels
    }

    // --- gesture awaiters ---

    private suspend fun strokeAwait(points: List<Pair<Float, Float>>, durationMs: Long): Boolean =
        suspendCancellableCoroutine { cont -> ControlAccessibilityService.stroke(points, durationMs) { ok -> if (cont.isActive) cont.resume(ok) } }

    private suspend fun tapAwait(x: Float, y: Float): Boolean =
        suspendCancellableCoroutine { cont -> ControlAccessibilityService.tap(x, y) { ok -> if (cont.isActive) cont.resume(ok) } }
}
