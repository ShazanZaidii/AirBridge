package com.shazan.airbridge.control.target

import android.content.Context
import android.os.PowerManager

/** #72: the phone's screen on when the cursor comes over (a switch, on by default), and on or off from a computer's keys. */
object ScreenWake {
    private const val PREF = "WAKE_ON_CURSOR"

    fun onCursor(ctx: Context): Boolean = ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE).getBoolean(PREF, true)
    fun setOnCursor(ctx: Context, on: Boolean) { ctx.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE).edit().putBoolean(PREF, on).apply() }

    fun isOn(ctx: Context): Boolean = (ctx.getSystemService(Context.POWER_SERVICE) as PowerManager).isInteractive

    /** Turns the screen on if it is off: a see-through activity that only does that and closes. The lock screen stays. */
    fun wake(ctx: Context) {
        if (isOn(ctx)) return
        com.shazan.airbridge.phone.unlock.WakeActivity.start(ctx)
    }
}
