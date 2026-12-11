package com.shazan.airbridge.control.accessibility

import android.accessibilityservice.AccessibilityService
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import com.shazan.airbridge.clipboard.ClipboardSync
import com.shazan.airbridge.connection.CapsRefresh
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * Optional accessibility service "AirBridge Typing & Clipboard": the only part of AirBridge that can
 * read screen content (res/xml/text_service_config.xml). It hosts no logic of its own:
 *  - [com.shazan.airbridge.control.target.TargetKeys] uses [instance] to find the focused field, type into it
 *    (accessibility input method on API 33+) and run copy/cut/paste/select-all;
 *  - its events feed [ClipboardSync.onAccessibilityEvent] (copy detection for automatic sync).
 * Everything degrades gracefully while it is off; the core [ControlAccessibilityService] never needs it.
 * Kept separate so the core service stays a gestures-only profile that banking/UPI apps don't flag.
 */
class TypingAccessibilityService : AccessibilityService() {

    companion object {
        private const val TAG = "AirBridgeText"
        @Volatile private var running: TypingAccessibilityService? = null
        private val _runningFlow = MutableStateFlow(false)

        /** The connected service, or null while it is off. Main-thread use only. */
        val instance: TypingAccessibilityService? get() = running

        /** True while the service is connected. */
        val isRunning: Boolean get() = running != null

        /** [isRunning] as a flow, for the UI. */
        val runningFlow: StateFlow<Boolean> = _runningFlow

        /** Switches this service off (Android offers no way to switch it back on): used around payment apps. False if it isn't connected. */
        fun turnOff(): Boolean {
            val s = running ?: return false
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                try { s.disableSelf() } catch (t: Throwable) { Log.w("AirBridgePayPause", "disableSelf", t) }
            }
            return true
        }

        /** DEBUG ONLY: enumerate the windows this service can see and locate the keyguard pattern grid
         *  by heuristic (big ~square clickable View in systemui). No view-ids needed. Throwaway probe. */
        fun debugFindPattern(onResult: (String) -> Unit) {
            val s = running ?: return onResult("no service")
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                val sb = StringBuilder()
                try {
                    val wins = s.windows
                    sb.append("windows=${wins.size}; ")
                    for (w in wins) {
                        val root = try { w.root } catch (t: Throwable) { null }
                        sb.append("[type=${w.type} pkg=${root?.packageName} active=${w.isActive}] ")
                        if (root != null) scanBigClickable(root, sb)
                    }
                } catch (t: Throwable) { sb.append("threw ${t.message}") }
                onResult(sb.toString())
            }
        }
        private fun scanBigClickable(n: android.view.accessibility.AccessibilityNodeInfo, sb: StringBuilder) {
            try {
                val r = android.graphics.Rect(); n.getBoundsInScreen(r)
                val w = r.width(); val h = r.height()
                if (n.isClickable && w > 500 && h > 500 && kotlin.math.abs(w - h) < 250) {
                    sb.append("CAND{cls=${n.className} id=${n.viewIdResourceName} b=$r} ")
                }
                for (i in 0 until n.childCount) n.getChild(i)?.let { scanBigClickable(it, sb) }
            } catch (_: Throwable) {}
        }
    }

    override fun onServiceConnected() {
        super.onServiceConnected()
        running = this
        changed(true)
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        event ?: return
        try { ClipboardSync.onAccessibilityEvent(event) } catch (t: Throwable) { Log.w(TAG, "clipboard signal", t) }
        // §13.4: only "the user did something now" (type and package), for where calls ring.
        try { com.shazan.airbridge.phone.PhonePresence.onAccessibilityEvent(event.eventType, event.packageName) } catch (_: Throwable) {}
        // §16: notice when an app-lock screen comes to / leaves the front (package + class only).
        try { com.shazan.airbridge.phone.unlock.AppLockWatch.onEvent(event.eventType, event.packageName, event.className) } catch (_: Throwable) {}
        // §16 calibration: learn the "switch to password" button from the one the user actually taps (any label).
        if (event.eventType == AccessibilityEvent.TYPE_VIEW_CLICKED) {
            try { com.shazan.airbridge.phone.unlock.UnlockCalibration.onViewClicked(event.text?.joinToString(" ")?.ifBlank { null } ?: event.contentDescription) } catch (_: Throwable) {}
        }
    }

    /** §16: the lock method shown on the keyguard bouncer right now (for lock-screen calibration), or null if the
     *  device isn't locked / no readable bouncer. */
    fun keyguardLockKind(): String? {
        val km = getSystemService(android.app.KeyguardManager::class.java)
        if (km?.isKeyguardLocked != true) return null
        val b = inspectBouncer()
        return when {
            b.patternGrid != null -> "pattern"
            b.digitKeys.size >= 8 -> "pin"
            b.hasTextField -> "password"
            else -> null
        }
    }

    override fun onInterrupt() {}

    /** §16: what the credential screen in front looks like, read live from the window tree. Only screen
     *  geometry and flags - never any entered text. Main-thread only (holds AccessibilityNodeInfo briefly). */
    data class Bouncer(
        val present: Boolean,
        val patternGrid: android.graphics.Rect? = null,   // big ~square clickable View (pattern)
        val digitKeys: Map<String, android.graphics.Rect> = emptyMap(), // "0".."9" → key centre box (PIN pad)
        val hasTextField: Boolean = false,                // an editable field (PIN/password typed in)
        val pkg: String? = null,
    )

    /** Read the credential view in front (keyguard bouncer or an app-lock screen). Main thread. */
    fun inspectBouncer(): Bouncer {
        return try {
            var grid: android.graphics.Rect? = null
            val digits = HashMap<String, android.graphics.Rect>()
            var field = false
            var pkg: String? = null
            for (w in windows) {
                val root = try { w.root } catch (_: Throwable) { null } ?: continue
                val p = root.packageName?.toString() ?: continue
                // keyguard bouncer lives in systemui; app locks live in the locking app's own window
                scan(root) { n, r ->
                    val cw = r.width(); val ch = r.height()
                    if (n.isClickable && cw > 450 && ch > 450 && kotlin.math.abs(cw - ch) < 300 &&
                        (n.className?.toString() == "android.view.View")) {
                        if (grid == null) { grid = android.graphics.Rect(r); pkg = p }
                    }
                    val t = n.text?.toString()?.trim()
                    if (n.isClickable && t != null && t.length == 1 && t[0] in '0'..'9' && !digits.containsKey(t)) {
                        digits[t] = android.graphics.Rect(r); if (pkg == null) pkg = p
                    }
                    if ((n.isEditable || n.className?.toString() == "android.widget.EditText")) { field = true; if (pkg == null) pkg = p }
                }
            }
            val present = grid != null || digits.size >= 8 || field
            Bouncer(present, grid, digits, field, pkg)
        } catch (t: Throwable) { Log.w("AirBridge.Unlock", "inspectBouncer", t); Bouncer(false) }
    }

    /** §16 password/PIN-as-text: put [text] into the editable credential field in front. Main thread. */
    fun typeCredential(text: String): Boolean {
        return try {
            var done = false
            for (w in windows) {
                val root = try { w.root } catch (_: Throwable) { null } ?: continue
                scan(root) { n, _ ->
                    if (!done && (n.isEditable || n.className?.toString() == "android.widget.EditText")) {
                        val args = android.os.Bundle().apply {
                            putCharSequence(android.view.accessibility.AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
                        }
                        done = n.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_SET_TEXT, args)
                    }
                }
                if (done) break
            }
            done
        } catch (t: Throwable) { Log.w("AirBridge.Unlock", "typeCredential", t); false }
    }

    /** §16: is an app-lock verify screen the front window right now? Authoritative live read (not event-timing),
     *  so system overlays on top of the lock can't fool it. vivo/Funtouch: com.android.settings + a digit pad,
     *  a password field, or the lock's characteristic text. Extended per-OEM by enrollment calibration later. */
    fun frontIsAppLock(): Boolean {
        return try {
            val lockers = com.shazan.airbridge.phone.unlock.UnlockProfile.lockerPkgs(this)
            for (w in windows) {
                val root = try { w.root } catch (_: Throwable) { null } ?: continue
                // The lock's own window is a known locker package (learned per device); its face sub-screen can have
                // a fingerprint overlay as the active window, so check every window, not just the active one.
                if (root.packageName?.toString() !in lockers) continue
                var pad = 0; var field = false; var marker = false
                scan(root) { n, _ ->
                    val t = n.text?.toString()?.lowercase()?.trim()
                    if (n.isClickable && t != null && t.length == 1 && t[0] in '0'..'9') pad++
                    if (n.isEditable || n.className?.toString() == "android.widget.EditText") field = true
                    if (t != null && (t.contains("encrypted") || t.contains("privacy password") ||
                            t.contains("use password") || t.contains("use pin") || t.contains("use pattern"))) marker = true
                }
                if (pad >= 8 || field || marker) return true
            }
            false
        } catch (_: Throwable) { false }
    }

    /** §16 calibration: find a credential-entry screen in front by structure alone (a PIN pad, a password field,
     *  or a pattern grid, from a window that isn't the keyguard or AirBridge itself) and return its package, so an
     *  unknown skin's app-lock host can be learned. Null if nothing lock-like is in front. */
    fun captureLocker(): String? {
        return try {
            for (w in windows) {
                val root = try { w.root } catch (_: Throwable) { null } ?: continue
                val p = root.packageName?.toString() ?: continue
                if (p == "com.shazan.airbridge" || p == "com.android.systemui") continue
                var pad = 0; var field = false; var square = false
                scan(root) { n, r ->
                    val t = n.text?.toString()?.trim()
                    if (n.isClickable && t != null && t.length == 1 && t[0] in '0'..'9') pad++
                    if (n.isEditable || n.className?.toString() == "android.widget.EditText") field = true
                    val cw = r.width(); val ch = r.height()
                    if (n.isClickable && cw > 450 && ch > 450 && kotlin.math.abs(cw - ch) < 300 &&
                        n.className?.toString() == "android.view.View") square = true
                }
                if (pad >= 8 || field || square) return p
            }
            null
        } catch (t: Throwable) { Log.w("AirBridge.Unlock", "captureLocker", t); null }
    }

    /** §16: click a visible button whose text matches one of [texts] (lower-cased, contains). For the app-lock
     *  "Use password" switch from its face/fingerprint sub-screen to the PIN/password entry. Returns the label it
     *  clicked (so it can be learned), or null if none matched. Main thread. */
    fun clickByText(texts: List<String>): String? {
        return try {
            var hit: String? = null
            for (w in windows) {
                val root = try { w.root } catch (_: Throwable) { null } ?: continue
                scan(root) { n, _ ->
                    if (hit != null) return@scan
                    val t = n.text?.toString()?.lowercase()?.trim() ?: return@scan
                    if (n.isClickable && texts.any { t == it || t.contains(it) }) {
                        if (n.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK)) hit = t
                    }
                }
                if (hit != null) break
            }
            hit
        } catch (t: Throwable) { Log.w("AirBridge.Unlock", "clickByText", t); null }
    }

    /** Depth-first walk, giving each node and its on-screen bounds to [visit]. */
    private inline fun scan(root: android.view.accessibility.AccessibilityNodeInfo, visit: (android.view.accessibility.AccessibilityNodeInfo, android.graphics.Rect) -> Unit) {
        val stack = ArrayDeque<android.view.accessibility.AccessibilityNodeInfo>()
        stack.addLast(root)
        var budget = 4000
        while (stack.isNotEmpty() && budget-- > 0) {
            val n = stack.removeLast()
            val r = android.graphics.Rect(); try { n.getBoundsInScreen(r) } catch (_: Throwable) {}
            try { visit(n, r) } catch (_: Throwable) {}
            for (i in 0 until n.childCount) n.getChild(i)?.let { stack.addLast(it) }
        }
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        shutdown()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        shutdown()
        super.onDestroy()
    }

    private fun shutdown() {
        if (running === this) running = null
        changed(running != null)
    }

    /** `type_target` in hello.caps follows this (§3.1): peers get a fresh hello. */
    private fun changed(on: Boolean) {
        if (_runningFlow.value == on) return
        _runningFlow.value = on
        Log.i(TAG, "typing & clipboard service ${if (on) "connected" else "stopped"}")
        try { CapsRefresh.poke() } catch (t: Throwable) { Log.w(TAG, "caps refresh", t) }
    }
}
