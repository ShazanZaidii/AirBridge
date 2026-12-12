package com.shazan.airbridge.control.accessibility

import android.util.Log
import android.view.accessibility.AccessibilityNodeInfo

/**
 * §16 (sideloaded build only): reads the lock screen / app-lock in front, and types or clicks on it. These sit on the
 * screen-reading [TypingAccessibilityService] as extensions in the `sideload` source set, so a Play build does not
 * contain any code that reads a lock screen or enters a credential.
 */

/** What the credential screen in front looks like, read live from the window tree. Only screen geometry and flags,
 *  never any entered text. Main-thread only (holds AccessibilityNodeInfo briefly). */
data class Bouncer(
    val present: Boolean,
    val patternGrid: android.graphics.Rect? = null,   // big ~square clickable View (pattern)
    val digitKeys: Map<String, android.graphics.Rect> = emptyMap(), // "0".."9" → key centre box (PIN pad)
    val hasTextField: Boolean = false,                // an editable field (PIN/password typed in)
    val pkg: String? = null,
)

/** The lock method shown on the keyguard bouncer right now (for lock-screen calibration), or null if the device
 *  isn't locked / no readable bouncer. */
fun TypingAccessibilityService.keyguardLockKind(): String? {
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

/** Read the credential view in front (keyguard bouncer or an app-lock screen). Main thread. */
fun TypingAccessibilityService.inspectBouncer(): Bouncer {
    return try {
        var grid: android.graphics.Rect? = null
        val digits = HashMap<String, android.graphics.Rect>()
        var field = false
        var pkg: String? = null
        for (w in windows) {
            val root = try { w.root } catch (_: Throwable) { null } ?: continue
            val p = root.packageName?.toString() ?: continue
            scanTree(root) { n, r ->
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

/** Password/PIN-as-text: put [text] into the editable credential field in front. Main thread. */
fun TypingAccessibilityService.typeCredential(text: String): Boolean {
    return try {
        var done = false
        for (w in windows) {
            val root = try { w.root } catch (_: Throwable) { null } ?: continue
            scanTree(root) { n, _ ->
                if (!done && (n.isEditable || n.className?.toString() == "android.widget.EditText")) {
                    val args = android.os.Bundle().apply {
                        putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
                    }
                    done = n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
                }
            }
            if (done) break
        }
        done
    } catch (t: Throwable) { Log.w("AirBridge.Unlock", "typeCredential", t); false }
}

/** Is an app-lock verify screen the front window right now? Authoritative live read (not event-timing), so system
 *  overlays on top of the lock can't fool it. Checks the known locker packages learned for this phone. */
fun TypingAccessibilityService.frontIsAppLock(): Boolean {
    return try {
        val lockers = com.shazan.airbridge.phone.unlock.UnlockProfile.lockerPkgs(this)
        for (w in windows) {
            val root = try { w.root } catch (_: Throwable) { null } ?: continue
            if (root.packageName?.toString() !in lockers) continue
            var pad = 0; var field = false; var marker = false
            scanTree(root) { n, _ ->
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

/** Calibration: find a credential-entry screen in front by structure alone (a PIN pad, a password field, or a pattern
 *  grid, from a window that isn't the keyguard or AirBridge itself) and return its package. Null if nothing lock-like. */
fun TypingAccessibilityService.captureLocker(): String? {
    return try {
        for (w in windows) {
            val root = try { w.root } catch (_: Throwable) { null } ?: continue
            val p = root.packageName?.toString() ?: continue
            if (p == "com.shazan.airbridge" || p == "com.android.systemui") continue
            var pad = 0; var field = false; var square = false
            scanTree(root) { n, r ->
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

/** Click a visible button whose text matches one of [texts] (lower-cased, contains). For the app-lock "Use password"
 *  switch. Returns the label it clicked (so it can be learned), or null if none matched. Main thread. */
fun TypingAccessibilityService.clickByText(texts: List<String>): String? {
    return try {
        var hit: String? = null
        for (w in windows) {
            val root = try { w.root } catch (_: Throwable) { null } ?: continue
            scanTree(root) { n, _ ->
                if (hit != null) return@scanTree
                val t = n.text?.toString()?.lowercase()?.trim() ?: return@scanTree
                if (n.isClickable && texts.any { t == it || t.contains(it) }) {
                    if (n.performAction(AccessibilityNodeInfo.ACTION_CLICK)) hit = t
                }
            }
            if (hit != null) break
        }
        hit
    } catch (t: Throwable) { Log.w("AirBridge.Unlock", "clickByText", t); null }
}

/** Depth-first walk, giving each node and its on-screen bounds to [visit]. */
private inline fun scanTree(root: AccessibilityNodeInfo, visit: (AccessibilityNodeInfo, android.graphics.Rect) -> Unit) {
    val stack = ArrayDeque<AccessibilityNodeInfo>()
    stack.addLast(root)
    var budget = 4000
    while (stack.isNotEmpty() && budget-- > 0) {
        val n = stack.removeLast()
        val r = android.graphics.Rect(); try { n.getBoundsInScreen(r) } catch (_: Throwable) {}
        try { visit(n, r) } catch (_: Throwable) {}
        for (i in 0 until n.childCount) n.getChild(i)?.let { stack.addLast(it) }
    }
}
