package com.shazan.airbridge.phone.unlock

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.core.app.NotificationCompat
import com.shazan.airbridge.R
import com.shazan.airbridge.app.Notifs
import com.shazan.airbridge.control.accessibility.TypingAccessibilityService
import com.shazan.airbridge.control.accessibility.captureLocker
import com.shazan.airbridge.control.accessibility.keyguardLockKind
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * §16 dynamic calibration. AirBridge watches, through the accessibility log, while the user triggers their own lock
 * once by hand, and learns what it needs to repeat it on this exact phone:
 *  - APP lock: the host app and the "switch to password/PIN" button (whatever its label, learned from the button the
 *    user actually taps, so a strange label like "touch me" works).
 *  - LOCK SCREEN: which method it is, and whether it matches what was enrolled.
 *
 * It never reads the PIN/pattern itself (that is not something an app can monitor): it only notes which buttons were
 * tapped to *reach* the lock. The real credential is still entered in Settings. No network, no model: the learning
 * is a few rules, entirely on the phone.
 *
 * The user picks which targets to calibrate; the watcher auto-stops once each chosen one is learnt. A live progress
 * notification covers the moment the lock screen hides AirBridge's own screen.
 */
object UnlockCalibration {
    enum class Kind { SCREEN, APPS }

    data class Progress(
        val running: Boolean = false,
        val finished: Boolean = false,
        val targets: Set<Kind> = emptySet(),
        val done: Set<Kind> = emptySet(),
        /** The lock-screen method AirBridge read (e.g. "pattern"), once the lock screen is learnt. */
        val screenType: String? = null,
        /** True if the read lock-screen method doesn't match what was enrolled. */
        val screenMismatch: Boolean = false,
    ) {
        val allDone: Boolean get() = targets.isNotEmpty() && done.containsAll(targets)
    }

    private const val MAX_MS = 180_000L
    private const val POLL_MS = 600L
    private val h = Handler(Looper.getMainLooper())

    private val _progress = MutableStateFlow(Progress())
    val progress: StateFlow<Progress> = _progress

    private lateinit var app: Context
    private var endsAt = 0L
    private var lastSwitch: String? = null

    fun active(): Boolean = _progress.value.running

    fun start(ctx: Context, targets: Set<Kind>) {
        if (targets.isEmpty()) return
        app = ctx.applicationContext
        endsAt = SystemClock.elapsedRealtime() + MAX_MS
        lastSwitch = null
        _progress.value = Progress(running = true, targets = targets)
        showNotification()
        h.removeCallbacks(poll)
        h.postDelayed(poll, POLL_MS)
    }

    /** Stop and clear, for a user cancel or after they close the result. No "partly learned" summary. */
    fun reset() { h.removeCallbacks(poll); _progress.value = Progress() }

    /** The button the user tapped (any label) - kept as the likely "switch to password" one unless it is a PIN
     *  digit. The last one before the keypad/field appears is what we learn. Digits are ignored: AirBridge does not
     *  record the PIN. */
    fun onViewClicked(text: CharSequence?) {
        if (!_progress.value.running || Kind.APPS !in _progress.value.targets) return
        val t = text?.toString()?.trim() ?: return
        if (t.isEmpty() || t.length > 40) return
        if (t.all { it.isDigit() }) return
        lastSwitch = t
    }

    private val poll = object : Runnable {
        override fun run() {
            var p = _progress.value
            if (!p.running) return
            if (SystemClock.elapsedRealtime() > endsAt) { finish(); return }
            val svc = TypingAccessibilityService.instance
            if (svc != null) {
                if (Kind.APPS in p.targets && Kind.APPS !in p.done) {
                    svc.captureLocker()?.let { pkg -> UnlockProfile.learnApp(app, pkg, lastSwitch); p = p.copy(done = p.done + Kind.APPS) }
                }
                if (Kind.SCREEN in p.targets && Kind.SCREEN !in p.done) {
                    svc.keyguardLockKind()?.let { type ->
                        val enrolled = UnlockVault.get(app, UnlockVault.Slot.SCREEN)?.kind?.name?.lowercase()
                        p = p.copy(done = p.done + Kind.SCREEN, screenType = type, screenMismatch = enrolled != null && enrolled != type)
                    }
                }
            }
            if (p != _progress.value) { _progress.value = p; showNotification() }
            if (p.allDone) { finish(); return }
            h.postDelayed(this, POLL_MS)
        }
    }

    private fun finish() {
        h.removeCallbacks(poll)
        _progress.value = _progress.value.copy(running = false, finished = true)
        doneNotification()
    }

    // --- notifications (for while the lock screen hides AirBridge) ---

    private fun stepLabel(k: Kind) = app.getString(if (k == Kind.SCREEN) R.string.unlock_calib_step_screen else R.string.unlock_calib_step_app)

    private fun showNotification() {
        val p = _progress.value
        val lines = p.targets.sorted().joinToString("\n") { k -> (if (k in p.done) "✓ " else "• ") + stepLabel(k) }
        val n = NotificationCompat.Builder(app, Notifs.CH_CONTROL)
            .setSmallIcon(android.R.drawable.ic_lock_idle_lock)
            .setContentTitle(app.getString(R.string.unlock_calib_title))
            .setContentText(app.getString(R.string.unlock_calib_notif_sub))
            .setStyle(NotificationCompat.BigTextStyle().bigText(app.getString(R.string.unlock_calib_notif_sub) + "\n\n" + lines))
            .setOngoing(true)
            .setUsesChronometer(true).setChronometerCountDown(true).setWhen(System.currentTimeMillis() + MAX_MS)
            .setOnlyAlertOnce(true)
            .build()
        Notifs.notify(Notifs.ID_CALIBRATION, n)
    }

    private fun doneNotification() {
        val p = _progress.value
        val title = app.getString(if (p.allDone) R.string.unlock_calib_learned else R.string.unlock_calib_partly)
        val lines = p.targets.sorted().joinToString("\n") { k -> (if (k in p.done) "✓ " else "✗ ") + stepLabel(k) }
        val n = NotificationCompat.Builder(app, Notifs.CH_CONTROL)
            .setSmallIcon(android.R.drawable.ic_lock_idle_lock)
            .setContentTitle(title)
            .setContentText(lines.replace("\n", "   "))
            .setStyle(NotificationCompat.BigTextStyle().bigText(lines))
            .setAutoCancel(true).setTimeoutAfter(10000)
            .build()
        Notifs.notify(Notifs.ID_CALIBRATION, n)
    }
}
