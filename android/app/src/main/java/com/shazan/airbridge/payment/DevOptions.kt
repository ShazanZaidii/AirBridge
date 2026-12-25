package com.shazan.airbridge.payment

import android.content.Context
import android.provider.Settings
import android.util.Log

/**
 * #37: some banks (Mashreq Pakistan) won't open while developer options or USB debugging are on. With the switch on,
 * payment pause also turns those off while such an app is in front and puts back exactly what was on. Needs the same
 * one-time permission as switching remote control back on (WRITE_SECURE_SETTINGS).
 */
object DevOptions {
    private const val PREF_ON = "PAYMENT_PAUSE_DEV_OFF"
    private const val PREF_SAVED = "PAYMENT_PAUSE_DEV_SAVED"
    /** Developer options, USB debugging, wireless debugging (Android 11+, by name: not public). */
    private val KEYS = listOf(Settings.Global.DEVELOPMENT_SETTINGS_ENABLED, Settings.Global.ADB_ENABLED, "adb_wifi_enabled")

    private fun prefs(ctx: Context) = ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE)

    fun isOn(ctx: Context): Boolean = prefs(ctx).getBoolean(PREF_ON, false)
    fun setOn(ctx: Context, on: Boolean) { prefs(ctx).edit().putBoolean(PREF_ON, on).apply() }

    /** Turns off what is on; remembers it first, on disk, so it comes back even after AirBridge restarts. */
    fun switchOff(ctx: Context) {
        if (!isOn(ctx) || !PaymentPause.canSwitchSecurely(ctx)) return
        if (prefs(ctx).contains(PREF_SAVED)) return // already off for this payment
        val cr = ctx.contentResolver
        val on = KEYS.filter { Settings.Global.getInt(cr, it, 0) == 1 }
        if (on.isEmpty()) return
        // apply() updates the in-memory prefs immediately (no blocking fsync in the launch race) and queues disk write.
        prefs(ctx).edit().putString(PREF_SAVED, on.joinToString(",")).apply()
        // Debugging first, developer options last: with developer options off Android hides the others.
        for (k in on.reversed()) try { Settings.Global.putInt(cr, k, 0) } catch (t: Throwable) { Log.w(TAG, "off $k", t) }
        Log.i(TAG, "developer options off for a payment app: $on")
    }

    /** Puts back what [switchOff] turned off. */
    fun restore(ctx: Context) {
        val saved = prefs(ctx).getString(PREF_SAVED, null) ?: return
        if (!PaymentPause.canSwitchSecurely(ctx)) return
        val cr = ctx.contentResolver
        for (k in saved.split(',').filter { it.isNotEmpty() }) try { Settings.Global.putInt(cr, k, 1) } catch (t: Throwable) { Log.w(TAG, "on $k", t) }
        prefs(ctx).edit().remove(PREF_SAVED).apply()
        Log.i(TAG, "developer options back: $saved")
    }

    private const val TAG = "AirBridge.DevOptions"
}
