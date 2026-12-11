package com.shazan.airbridge.phone.unlock

import android.app.Activity
import android.app.KeyguardManager
import android.os.Bundle
import android.util.Log

/**
 * Invisible screen that wakes the phone and asks Android to put its lock screen away (§16). Android does that
 * without a PIN only while the lock screen is trusted (Extend Unlock); [PhoneUnlock] checks that first, so the
 * PIN pad is never brought up for a computer.
 */
class UnlockActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setShowWhenLocked(true)
        setTurnScreenOn(true)
        val km = getSystemService(KeyguardManager::class.java)
        if (km == null) { done(false, "failed"); return }
        if (!km.isKeyguardLocked) { done(true, null); return }
        if (km.isDeviceLocked) { done(false, "needs_pin"); return } // trust ran out a moment ago
        km.requestDismissKeyguard(this, object : KeyguardManager.KeyguardDismissCallback() {
            override fun onDismissSucceeded() = done(true, null)
            override fun onDismissCancelled() = done(false, "cancelled")
            override fun onDismissError() = done(false, "failed")
        })
    }

    private fun done(ok: Boolean, reason: String?) {
        Log.i("AirBridge.Unlock", "dismiss: ok=$ok reason=$reason")
        PhoneUnlock.finish(ok, reason)
        finish()
        overridePendingTransition(0, 0)
    }
}
