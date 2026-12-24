package com.shazan.airbridge.app

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.SystemClock
import android.util.Log

/**
 * #73: AirBridge can be closed for real. Quit (the notification's action, or Settings) and Android's Force stop both mean
 * "stop until I open AirBridge again": no connecting, no looking for devices, the Accessibility services left as they are.
 *
 * Force stop alone couldn't do that (measured on Android 17): Android binds the notification listener again 0.1 s later,
 * which takes AirBridge out of the stopped state, and since Android 15 an app that leaves it gets BOOT_COMPLETED. So
 * AirBridge took that for a restart of the phone, started connecting a second later and even switched its
 * Accessibility services back on. Opening any AirBridge screen ends it.
 */
object AppQuit {
    private const val TAG = "AirBridge.Quit"
    private const val PREF_QUIT = "QUIT_BY_USER"
    /** The last exit that was a Force stop and already counted (its time), so one isn't read twice. */
    private const val PREF_SEEN_STOP = "QUIT_SEEN_FORCE_STOP"
    /** A real boot sends BOOT_COMPLETED within minutes; one later than this is Android telling a force-stopped app it runs. */
    private const val BOOT_WINDOW_MS = 10 * 60_000L

    private fun prefs(ctx: Context) = ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE)

    fun isQuit(ctx: Context): Boolean = prefs(ctx).getBoolean(PREF_QUIT, false)

    /** Quit pressed: everything stops until AirBridge is opened again. */
    fun quit(ctx: Context) {
        val app = ctx.applicationContext
        Log.i(TAG, "quit: nothing connects until AirBridge is opened again")
        prefs(app).edit().putBoolean(PREF_QUIT, true).apply()
        for (c in listOf(AirBridgeService::class.java, com.shazan.airbridge.airweb.AirWebService::class.java, com.shazan.airbridge.mirror.MirrorService::class.java)) {
            try { app.stopService(Intent(app, c)) } catch (t: Throwable) { Log.w(TAG, "stop ${c.simpleName}", t) }
        }
        try { com.shazan.airbridge.connection.ConnectionHub.stop() } catch (t: Throwable) { Log.w(TAG, "hub", t) }
    }

    /** An AirBridge screen was opened: the quit is over. True when it was quit (its Accessibility services get checked again). */
    fun opened(ctx: Context): Boolean {
        if (!isQuit(ctx)) return false
        Log.i(TAG, "opened again after a quit")
        prefs(ctx).edit().putBoolean(PREF_QUIT, false).apply()
        return true
    }

    /**
     * At process start: whether the last time AirBridge ended was a Force stop that hasn't been counted yet. Read before
     * anything puts the Accessibility services back, since that would undo it.
     */
    fun noteForceStop(ctx: Context) {
        if (Build.VERSION.SDK_INT < 30) return
        val last = try {
            (ctx.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getHistoricalProcessExitReasons(ctx.packageName, 0, 1).firstOrNull()
        } catch (t: Throwable) { null } ?: return
        if (last.reason != ApplicationExitInfo.REASON_USER_REQUESTED) return
        if (prefs(ctx).getLong(PREF_SEEN_STOP, 0L) >= last.timestamp) return
        // "Remove from recents" is a user request too on some phones: only a real Force stop (its BOOT_COMPLETED below,
        // or this wording) counts as a quit.
        val forceStop = last.description?.contains("remove task", ignoreCase = true) != true
        prefs(ctx).edit().putLong(PREF_SEEN_STOP, last.timestamp).apply()
        if (forceStop) {
            Log.i(TAG, "AirBridge was force stopped: it stays stopped until it is opened")
            prefs(ctx).edit().putBoolean(PREF_QUIT, true).apply()
        }
    }

    /** BOOT_COMPLETED long after the phone started: Android 15+ telling AirBridge it left the stopped state (a Force stop). */
    fun bootIsAfterForceStop(): Boolean = SystemClock.elapsedRealtime() > BOOT_WINDOW_MS

    fun markQuit(ctx: Context) { prefs(ctx).edit().putBoolean(PREF_QUIT, true).apply() }

    /** The notification's Quit. */
    class Receiver : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = quit(context)
    }
}
