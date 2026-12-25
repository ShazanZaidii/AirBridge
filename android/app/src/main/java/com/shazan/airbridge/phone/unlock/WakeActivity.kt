package com.shazan.airbridge.phone.unlock

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.util.Log

/**
 * §16: turns the screen on for Unlock with Touch ID where a wake lock may not (Android 15 and later without "Turn screen
 * on", #56). Nothing to see: it is see-through, shows over the lock screen only for the moment the screen needs to come on,
 * and closes before the unlock swipes, so every touch reaches the lock screen.
 */
class WakeActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setShowWhenLocked(true)
        setTurnScreenOn(true)
    }

    override fun onResume() {
        super.onResume()
        window.decorView.postDelayed({ finish(); overridePendingTransition(0, 0) }, 250)
    }

    companion object {
        fun start(ctx: Context) {
            try {
                ctx.startActivity(Intent(ctx, WakeActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION or Intent.FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS))
            } catch (t: Throwable) { Log.w("AirBridge.Unlock", "WakeActivity", t) }
        }
    }
}
