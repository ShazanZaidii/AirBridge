package com.shazan.airbridge.payment

import org.junit.Assert.assertEquals
import org.junit.Test

class PaymentFrontTest {
    private val paytm = Front("net.one97.paytm", "net.one97.paytm.AJRJarvisSplash")

    @Test fun aPaymentAppsFingerprintPromptDoesNotLeaveIt() {
        var f = PaymentFront.next(Front(null, null), 1, paytm.pkg, paytm.cls)
        f = PaymentFront.next(f, 2, paytm.pkg, paytm.cls)                       // paused under the prompt
        f = PaymentFront.next(f, 1, "com.android.systemui", "BiometricPrompt")  // the prompt itself
        assertEquals(paytm, f)
    }

    @Test fun anotherAppComingForwardLeavesIt() {
        val f = PaymentFront.next(paytm, 1, "com.bbk.launcher2", "Launcher")
        assertEquals("com.bbk.launcher2", f.pkg)
    }

    @Test fun otherAppsArePausedAsBefore() {
        val chrome = Front("com.android.chrome", "Main")
        assertEquals(Front(null, null), PaymentFront.next(chrome, 2, chrome.pkg, chrome.cls))
        assertEquals("com.android.systemui", PaymentFront.next(chrome, 1, "com.android.systemui", "X").pkg)
    }

    @Test fun earlyShortcutAndInteractionEventsBringPaymentAppForward() {
        val launcher = Front("com.google.android.apps.nexuslauncher", "Launcher")
        assertEquals(paytm.pkg, PaymentFront.next(launcher, 8, paytm.pkg, null).pkg)
        assertEquals(paytm.pkg, PaymentFront.next(launcher, 7, paytm.pkg, null).pkg)
        // Non-payment apps do not change foreground on interaction/shortcut events.
        assertEquals(launcher, PaymentFront.next(launcher, 7, "com.whatsapp", null))
        assertEquals(launcher, PaymentFront.next(launcher, 8, "com.whatsapp", null))
    }
}
