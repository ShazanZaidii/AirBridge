package com.shazan.airbridge.payment

/** The app in front, from usage events. Pure, for the tests. */
data class Front(val pkg: String?, val cls: String?)

object PaymentFront {
    /**
     * System windows that come up over an app without it being left: a payment app's own fingerprint prompt (vivo and
     * others run it as a system activity), a permission question. Over a payment app they keep it in front; the services
     * and developer options came back on behind Paytm's fingerprint prompt before.
     */
    /** System overlays that keep a payment app in front when they appear over it. */
    val OVERLAYS: Set<String> = setOf("com.android.systemui", "com.android.permissioncontroller", "com.google.android.permissioncontroller")

    /**
     * [type]: 1 = ACTIVITY_RESUMED, 2 = ACTIVITY_PAUSED, 7 = USER_INTERACTION, 8 = SHORTCUT_INVOCATION (UsageEvents).
     * Early launch signals (7, 8) for a payment app treat it as coming forward immediately, before ACTIVITY_RESUMED lands.
     */
    fun next(fg: Front, type: Int, pkg: String?, cls: String?): Front = when (type) {
        1 -> if (PaymentApps.isPayment(fg.pkg) && pkg in OVERLAYS) fg else Front(pkg, cls)
        // A payment app paused under a prompt is still the app in front; it is left when another app comes forward.
        2 -> if (pkg == fg.pkg && cls == fg.cls && !PaymentApps.isPayment(fg.pkg)) Front(null, null) else fg
        7, 8 -> if (PaymentApps.isPayment(pkg)) Front(pkg, cls) else fg
        else -> fg
    }
}
