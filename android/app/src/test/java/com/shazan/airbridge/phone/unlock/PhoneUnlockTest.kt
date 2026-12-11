package com.shazan.airbridge.phone.unlock

import com.shazan.airbridge.phone.unlock.PhoneUnlock.Lock
import com.shazan.airbridge.phone.unlock.PhoneUnlock.Plan
import org.junit.Assert.assertEquals
import org.junit.Test

class PhoneUnlockTest {
    private val trustedLocked = Lock(screenOn = false, keyguard = true, needsCredential = false)
    private val pinLocked = Lock(screenOn = true, keyguard = true, needsCredential = true)
    private val open = Lock(screenOn = true, keyguard = false, needsCredential = false)

    @Test fun switchedOffNeverActs() {
        assertEquals(Plan.NOT_ALLOWED, PhoneUnlock.plan(false, trustedLocked))
        assertEquals(Plan.NOT_ALLOWED, PhoneUnlock.plan(false, open))
    }

    @Test fun trustedLockScreenOpens() = assertEquals(Plan.OPEN, PhoneUnlock.plan(true, trustedLocked))

    @Test fun pinNeededNeverShowsThePad() = assertEquals(Plan.NEEDS_PIN, PhoneUnlock.plan(true, pinLocked))

    @Test fun alreadyOpenIsDone() = assertEquals(Plan.ALREADY_OPEN, PhoneUnlock.plan(true, open))

    @Test fun screenOffWithoutKeyguardStillWakes() =
        assertEquals(Plan.OPEN, PhoneUnlock.plan(true, Lock(screenOn = false, keyguard = false, needsCredential = false)))
}
