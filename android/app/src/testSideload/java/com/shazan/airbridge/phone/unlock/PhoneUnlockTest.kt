package com.shazan.airbridge.phone.unlock

import com.shazan.airbridge.phone.unlock.PhoneUnlock.Lock
import com.shazan.airbridge.phone.unlock.PhoneUnlock.Plan
import org.junit.Assert.assertEquals
import org.junit.Test

class PhoneUnlockTest {
    private val swipeLocked = Lock(screenOn = false, keyguard = true, needsCredential = false)
    private val secureLocked = Lock(screenOn = true, keyguard = true, needsCredential = true)
    private val open = Lock(screenOn = true, keyguard = false, needsCredential = false)

    @Test fun switchedOffNeverActs() {
        assertEquals(Plan.NOT_ALLOWED, PhoneUnlock.plan(false, true, secureLocked))
        assertEquals(Plan.NOT_ALLOWED, PhoneUnlock.plan(false, false, open))
    }

    @Test fun alreadyOpenIsDone() = assertEquals(Plan.ALREADY_OPEN, PhoneUnlock.plan(true, true, open))

    @Test fun secureLockWithEnrolledCredentialOpens() =
        assertEquals(Plan.OPEN, PhoneUnlock.plan(true, true, secureLocked))

    @Test fun secureLockWithoutEnrollmentAsksToEnroll() =
        assertEquals(Plan.NEEDS_ENROLL, PhoneUnlock.plan(true, false, secureLocked))

    @Test fun swipeOnlyKeyguardOpensWithoutEnrollment() =
        assertEquals(Plan.OPEN, PhoneUnlock.plan(true, false, swipeLocked))

    @Test fun screenOffWithoutKeyguardStillWakes() =
        assertEquals(Plan.OPEN, PhoneUnlock.plan(true, true, Lock(screenOn = false, keyguard = false, needsCredential = false)))

    @Test fun theStateSaysWhichLockIsUp() {
        fun what(l: Lock, app: Boolean) = PhoneUnlock.stateMessage(true, true, true, app, l).optString("what", "")
        assertEquals("app", what(open, app = true))
        assertEquals("screen", what(secureLocked, app = false))
        assertEquals("off", what(swipeLocked, app = false))
        assertEquals("", what(open, app = false))
    }
}
