package com.shazan.airbridge.payment

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PaymentLaunchMatchTest {
    private val labels = mapOf(
        "paytm" to "net.one97.paytm",
        "phonepe" to "com.phonepe.app",
        "google pay" to "com.google.android.apps.nbu.paisa.user",
        "gpay" to "com.google.android.apps.nbu.paisa.user",
        "mashreq" to "com.mashreq.bank",
    )

    @Test fun exactLabelMatchesCaseInsensitively() {
        assertEquals("net.one97.paytm", PaymentLaunchMatch.matchLabel(listOf("Paytm"), labels))
        assertEquals("com.google.android.apps.nbu.paisa.user", PaymentLaunchMatch.matchLabel(listOf("  Google   Pay "), labels))
        assertEquals("com.mashreq.bank", PaymentLaunchMatch.matchLabel(listOf("MASHREQ"), labels))
    }

    @Test fun launcherNotificationBadgesAndWorkSuffixesMatch() {
        assertEquals("net.one97.paytm", PaymentLaunchMatch.matchLabel(listOf("Paytm, 2 notifications"), labels))
        assertEquals("com.phonepe.app", PaymentLaunchMatch.matchLabel(listOf("PhonePe (Work)"), labels))
        assertEquals("com.google.android.apps.nbu.paisa.user", PaymentLaunchMatch.matchLabel(listOf("Google Pay · 1 new notification"), labels))
        assertEquals("com.mashreq.bank", PaymentLaunchMatch.matchLabel(listOf("Mashreq\nBanking"), labels))
    }

    @Test fun recentsAndChooserActionPrefixesMatch() {
        assertEquals("net.one97.paytm", PaymentLaunchMatch.matchLabel(listOf("Open Paytm"), labels))
        assertEquals("com.phonepe.app", PaymentLaunchMatch.matchLabel(listOf("Switch to PhonePe, recent app"), labels))
        assertEquals("com.google.android.apps.nbu.paisa.user", PaymentLaunchMatch.matchLabel(listOf("Launch GPay"), labels))
    }

    @Test fun unrelatedLabelsAndSubstringsDoNotFalseTrigger() {
        assertNull(PaymentLaunchMatch.matchLabel(listOf("Paytm notes"), labels))
        assertNull(PaymentLaunchMatch.matchLabel(listOf("My PhonePe receipts"), labels))
        assertNull(PaymentLaunchMatch.matchLabel(listOf("Settings", "WhatsApp", ""), labels))
        assertNull(PaymentLaunchMatch.matchLabel(listOf("Paytm"), emptyMap()))
    }

    @Test fun launchSurfacesIncludeHomeAndSystemChoosersButNotRegularApps() {
        val homes = setOf("com.google.android.apps.nexuslauncher", "com.bbk.launcher2")
        assertTrue(PaymentLaunchMatch.isLaunchSurface("com.google.android.apps.nexuslauncher", homes))
        assertTrue(PaymentLaunchMatch.isLaunchSurface("com.bbk.launcher2", homes))
        assertTrue(PaymentLaunchMatch.isLaunchSurface("com.android.systemui", homes))
        assertTrue(PaymentLaunchMatch.isLaunchSurface("com.android.intentresolver", homes))
        assertFalse(PaymentLaunchMatch.isLaunchSurface("com.whatsapp", homes))
        assertFalse(PaymentLaunchMatch.isLaunchSurface("com.android.settings", homes))
        assertFalse(PaymentLaunchMatch.isLaunchSurface(null, homes))
    }
}
