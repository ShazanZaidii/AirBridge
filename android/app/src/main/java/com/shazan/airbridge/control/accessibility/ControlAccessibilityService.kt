package com.shazan.airbridge.control.accessibility

import android.accessibilityservice.AccessibilityService
import android.content.res.Configuration
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import com.shazan.airbridge.connection.CapsRefresh
import com.shazan.airbridge.control.InputRouter
import com.shazan.airbridge.control.RemoteControlSetup
import com.shazan.airbridge.control.target.TargetController
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * Core accessibility service "AirBridge Universal Control": hosts the target role (virtual cursor,
 * gestures, global actions). All protocol logic lives in [TargetController]; messages arrive via
 * [InputRouter] / PeerBus.
 *
 * Gestures-only profile (res/xml/accessibility_service_config.xml): it cannot read the screen and
 * receives no events. Typing, copy/paste and copy detection need screen content and live in the
 * optional [TypingAccessibilityService].
 */
class ControlAccessibilityService : AccessibilityService() {

    companion object {
        @Volatile private var running: ControlAccessibilityService? = null
        private val _runningFlow = MutableStateFlow(false)

        /** True while the accessibility service is connected. */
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

        /**
         * §16: dispatch one continuous stroke through the given screen points. Used to reveal the keyguard
         * bouncer (a swipe) and to draw a lock-screen pattern. Runs on the main thread; [onDone] gets whether
         * the gesture completed (false if the service is off or Android cancelled it).
         */
        fun stroke(points: List<Pair<Float, Float>>, durationMs: Long, onDone: (Boolean) -> Unit) {
            val s = running ?: return onDone(false)
            if (points.isEmpty()) return onDone(false)
            val path = android.graphics.Path().apply {
                moveTo(points.first().first, points.first().second)
                points.drop(1).forEach { lineTo(it.first, it.second) }
            }
            val g = android.accessibilityservice.GestureDescription.Builder()
                .addStroke(android.accessibilityservice.GestureDescription.StrokeDescription(path, 0, durationMs.coerceIn(1, 60_000)))
                .build()
            val cb = object : AccessibilityService.GestureResultCallback() {
                override fun onCompleted(gd: android.accessibilityservice.GestureDescription?) { onDone(true) }
                override fun onCancelled(gd: android.accessibilityservice.GestureDescription?) { onDone(false) }
            }
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                val dispatched = try { s.dispatchGesture(g, cb, null) } catch (t: Throwable) { Log.w("AirBridge.Unlock", "stroke", t); false }
                if (!dispatched) onDone(false)
            }
        }

        /** §16: a single tap at one point (for a PIN pad key / an OK button). */
        fun tap(x: Float, y: Float, onDone: (Boolean) -> Unit) = stroke(listOf(x to y, x to y), 50, onDone)

        /** DEBUG ONLY: draw a stroke through dot centres to test whether the keyguard pattern view accepts
         *  an accessibility gesture. Never ships a credential; the dots come from the broadcast. */
        fun debugStroke(points: List<Pair<Float, Float>>, onResult: (String) -> Unit) {
            val s = running ?: return onResult("no service")
            val path = android.graphics.Path().apply {
                moveTo(points.first().first, points.first().second)
                points.drop(1).forEach { lineTo(it.first, it.second) }
            }
            val g = android.accessibilityservice.GestureDescription.Builder()
                .addStroke(android.accessibilityservice.GestureDescription.StrokeDescription(path, 0, 900))
                .build()
            val cb = object : AccessibilityService.GestureResultCallback() {
                override fun onCompleted(gd: android.accessibilityservice.GestureDescription?) { onResult("completed") }
                override fun onCancelled(gd: android.accessibilityservice.GestureDescription?) { onResult("cancelled") }
            }
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                val dispatched = try { s.dispatchGesture(g, cb, null) } catch (t: Throwable) { onResult("threw ${t.message}"); false }
                if (!dispatched) onResult("not dispatched")
            }
        }
    }

    private var controller: TargetController? = null

    override fun onServiceConnected() {
        super.onServiceConnected()
        // A re-connect without unbind must not leave the old overlay (and its cursor) behind.
        controller?.let { old ->
            if (InputRouter.target === old) InputRouter.target = null
            try { old.stop() } catch (t: Throwable) { Log.w("AirBridgeInput", "old controller stop", t) }
        }
        val c = TargetController(this)
        c.start()
        controller = c
        InputRouter.target = c
        InputRouter.install(this)
        running = this
        changed(true)
        RemoteControlSetup.onServiceOn()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        controller?.onConfigurationChanged()
    }

    /** No event types are declared, so nothing arrives here. */
    override fun onAccessibilityEvent(event: AccessibilityEvent?) {}

    override fun onInterrupt() {}

    override fun onDestroy() {
        shutdown()
        super.onDestroy()
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        shutdown()
        return super.onUnbind(intent)
    }

    private fun shutdown() {
        val c = controller ?: return
        if (InputRouter.target === c) InputRouter.target = null
        c.stop()
        controller = null
        if (running === this) running = null
        changed(false)
    }

    /** `ctl_target` in hello.caps follows this (§3.1): peers get a fresh hello. */
    private fun changed(on: Boolean) {
        if (_runningFlow.value == on) return
        _runningFlow.value = on
        Log.i("AirBridgeInput", "accessibility service ${if (on) "connected" else "stopped"}")
        try { CapsRefresh.poke() } catch (t: Throwable) { Log.w("AirBridgeInput", "caps refresh", t) }
    }
}
