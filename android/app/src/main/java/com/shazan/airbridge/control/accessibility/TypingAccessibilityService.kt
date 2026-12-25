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

        /** Whether the on-screen keyboard is open (false when the service is off: not known). Main thread. */
        fun keyboardShown(): Boolean = try {
            running?.windows?.any { it.type == android.view.accessibility.AccessibilityWindowInfo.TYPE_INPUT_METHOD } == true
        } catch (_: Exception) { false }

        /** The home screen (or its app drawer, or the open apps) is in front; null = not known, the service is off. Main thread. */
        fun homeInFront(): Boolean? {
            val s = running ?: return null
            return try {
                val home = s.packageManager.resolveActivity(android.content.Intent(android.content.Intent.ACTION_MAIN).addCategory(android.content.Intent.CATEGORY_HOME),
                    android.content.pm.PackageManager.MATCH_DEFAULT_ONLY)?.activityInfo?.packageName ?: return null
                s.windows.firstOrNull { it.type == android.view.accessibility.AccessibilityWindowInfo.TYPE_APPLICATION && it.isActive }?.root?.packageName == home
            } catch (_: Exception) { null }
        }

        /** Switches this service off (Android offers no way to switch it back on): used around payment apps. False if it isn't connected. */
        fun turnOff(): Boolean {
            val s = running ?: return false
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                try { s.disableSelf() } catch (t: Throwable) { Log.w("AirBridgePayPause", "disableSelf", t) }
            }
            return true
        }

    }

    override fun onServiceConnected() {
        super.onServiceConnected()
        running = this
        // Asked for here, not in the XML: a changed XML switches the service off when the app updates. Toasts ("Copied") and
        // the ids of tapped icons, for noticing a copy on phones without Android's clipboard preview.
        try {
            serviceInfo = serviceInfo.apply {
                eventTypes = eventTypes or AccessibilityEvent.TYPE_NOTIFICATION_STATE_CHANGED
                flags = flags or android.accessibilityservice.AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
                // Deliver click and window events immediately instead of batching for 100 ms (faster banking-app pause).
                notificationTimeout = 0
            }
        } catch (t: Throwable) { Log.w(TAG, "service info", t) }
        ClipboardSync.onTypingServiceOn()
        com.shazan.airbridge.payment.PaymentPause.onTypingServiceConnected(this)
        changed(true)
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        event ?: return
        // Fast path first: switch off accessibility services the instant a banking app icon is tapped or its window opens.
        try { com.shazan.airbridge.payment.PaymentPause.onAccessibilityEvent(this, event) } catch (_: Throwable) {}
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

    override fun onInterrupt() {}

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
