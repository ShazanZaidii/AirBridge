package com.shazan.airbridge.phone.unlock

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

/**
 * §16 dynamic calibration: what an app lock looks like on *this* phone, so unlocking adapts to any Android skin
 * instead of hard-coding one OEM. Starts from a broad built-in list of known lock hosts and grows by learning:
 * the first time an app lock is opened (from the menu, say), AirBridge records that phone's locker package and the
 * exact "switch to password/PIN" button text it used, so every detection and unlock after it is reliable.
 *
 * None of this is secret (package names, button labels), so it lives in plain prefs; the credential itself stays
 * sealed in [UnlockVault].
 */
object UnlockProfile {
    private const val PREFS = "AirBridgeUnlockProfile"

    /** App-lock hosts seen across common Android skins. Learned packages are added to these. */
    private val DEFAULT_LOCKER_PKGS = setOf(
        "com.android.settings",        // vivo/iQOO (com.vivo.settings.secret), OnePlus, many AOSP-based
        "com.iqoo.secure",             // iQOO/vivo i Manager
        "com.miui.securitycenter",     // Xiaomi/MIUI/HyperOS
        "com.coloros.safecenter",      // Oppo/Realme/ColorOS
        "com.oplus.safecenter",        // newer ColorOS/OxygenOS
        "com.oppo.safe",
        "com.huawei.systemmanager",    // Huawei/Honor
        "com.samsung.android.security", // Samsung (varies)
    )

    /** "Switch method" button labels, lower-cased. Learned labels are added. */
    private val DEFAULT_SWITCH_TEXTS = listOf(
        "use password", "use pin", "use pattern", "enter password", "enter pin",
        "use other", "password", "pin",
    )

    fun lockerPkgs(ctx: Context): Set<String> =
        DEFAULT_LOCKER_PKGS + (prefs(ctx).getStringSet("locker_pkgs", emptySet()) ?: emptySet())

    fun switchTexts(ctx: Context): List<String> {
        val learned = prefs(ctx).getString("switch_texts", null)?.let { s ->
            try { JSONArray(s).let { a -> List(a.length()) { a.getString(it) } } } catch (_: Throwable) { emptyList() }
        } ?: emptyList()
        // learned first (most specific to this device), then the broad defaults
        return (learned + DEFAULT_SWITCH_TEXTS).distinct()
    }

    /** Record what worked, so next time is reliable on this exact phone. [switchText] may be null (none needed). */
    fun learnApp(ctx: Context, lockerPkg: String?, switchText: String?) {
        val p = prefs(ctx)
        if (!lockerPkg.isNullOrBlank() && lockerPkg !in DEFAULT_LOCKER_PKGS) {
            val cur = p.getStringSet("locker_pkgs", emptySet())?.toMutableSet() ?: mutableSetOf()
            if (cur.add(lockerPkg)) p.edit().putStringSet("locker_pkgs", cur).apply()
        }
        if (!switchText.isNullOrBlank()) {
            val t = switchText.lowercase().trim()
            val cur = (p.getString("switch_texts", null)?.let { s ->
                try { JSONArray(s).let { a -> List(a.length()) { a.getString(it) } } } catch (_: Throwable) { emptyList() }
            } ?: emptyList()).toMutableList()
            if (t !in cur && t !in DEFAULT_SWITCH_TEXTS) { cur.add(0, t); p.edit().putString("switch_texts", JSONArray(cur).toString()).apply() }
        }
    }

    fun clear(ctx: Context) = prefs(ctx).edit().clear().apply()

    private fun prefs(ctx: Context) = ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
}
