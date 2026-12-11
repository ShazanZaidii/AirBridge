package com.shazan.airbridge.phone.unlock

import android.view.accessibility.AccessibilityEvent

/**
 * §16: knows when an app-lock screen is in front, so a computer can open it with Touch ID the same way it opens the
 * phone's own lock screen. Fed the window-change events the "Typing & Clipboard" accessibility service already
 * receives - only the front window's package and class, nothing read from inside it.
 *
 * On vivo/Funtouch the App Lock verify screen is `com.vivo.settings.secret.PasswordActivity` inside
 * `com.android.settings`. It stays in front (same package) across its own face→password sub-screens, and goes away
 * only when the locked app itself (or the launcher) comes forward.
 */
object AppLockWatch {
    /** Known app-lock verify activities. Add others as devices are tested. */
    private val KNOWN = setOf("com.vivo.settings.secret.PasswordActivity")
    private const val LOCKER_PKG = "com.android.settings"

    @Volatile private var appLock = false

    /** Authoritative: a live read of the front window (survives system overlays); falls back to the event flag
     *  only if the screen-reading service is off. */
    fun inFront(): Boolean {
        com.shazan.airbridge.control.accessibility.TypingAccessibilityService.instance?.let {
            return try { it.frontIsAppLock() } catch (_: Throwable) { appLock }
        }
        return appLock
    }

    fun onEvent(type: Int, pkg: CharSequence?, cls: CharSequence?) {
        if (type != AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) return
        val p = pkg?.toString() ?: return
        val c = cls?.toString() ?: return
        // Ignore our own overlay, the keyboard, toasts and popups - they don't change which app is in front.
        if (p == "com.shazan.airbridge") return
        if (c.contains("InputMethod") || c.contains("Toast") || c.contains("PopupWindow") || c.endsWith("Dialog")) return
        // Only a real activity transition changes which app is in front. System overlays that sit on top of the
        // lock (vivo's fingerprint UI, status bar, gesture/daemon bars) fire window-state events with a generic
        // widget/view class - ignore those, or they'd wrongly clear the flag while the lock is still showing.
        if (c.startsWith("android.widget.") || c.startsWith("android.view.") || c.startsWith("android.inputmethodservice.")) return
        val before = appLock
        appLock = KNOWN.contains(c) || (p == LOCKER_PKG && c.contains("secret") && c.contains("Password"))
        if (com.shazan.airbridge.BuildConfig.DEBUG) android.util.Log.i("AirBridge.Unlock", "winstate pkg=$p cls=$c appLock:$before->$appLock")
    }

    /** The lock screen can clear it directly (e.g. after a successful app unlock the app itself comes forward). */
    fun clear() { appLock = false }
}
