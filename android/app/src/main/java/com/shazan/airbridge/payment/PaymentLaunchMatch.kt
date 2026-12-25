package com.shazan.airbridge.payment

/**
 * Pure matching logic for spotting a tap on a protected banking/payment app's icon in a launcher,
 * Recents, notification shade or app chooser, so [PaymentPause] can switch off our accessibility
 * services before the banking app's process finishes starting.
 */
object PaymentLaunchMatch {
    /**
     * System surfaces outside the Home launcher where tapping a labelled item can launch a payment app:
     * Recents / notification shade (`com.android.systemui`) and Android's "Open with" chooser.
     */
    val SYSTEM_LAUNCH_SURFACES: Set<String> = setOf(
        "com.android.systemui",
        "android",
        "com.android.intentresolver",
    )

    /** Excluded when resolving CATEGORY_HOME: vivo registers `com.android.settings/.FallbackHome` as a HOME activity. */
    val NOT_LAUNCHERS: Set<String> = setOf("com.android.settings")

    private val ACTION_PREFIXES = listOf("open ", "launch ", "switch to ")
    private val META_SEPARATORS = charArrayOf(',', '·', '•', '\n', '(', '–', '—', ':', ';')

    fun normalize(text: CharSequence?): String {
        if (text.isNullOrBlank()) return ""
        val sb = StringBuilder(text.length)
        var space = false
        for (i in 0 until text.length) {
            val ch = text[i]
            if (ch.isWhitespace()) {
                if (sb.isNotEmpty()) space = true
            } else {
                if (space) { sb.append(' '); space = false }
                sb.append(ch.lowercaseChar())
            }
        }
        return sb.toString()
    }

    fun isLaunchSurface(pkg: String?, homePackages: Set<String>): Boolean =
        pkg != null && (pkg in homePackages || pkg in SYSTEM_LAUNCH_SURFACES)

    /**
     * Returns the package name of the protected app matching any candidate string from a launcher/system
     * `TYPE_VIEW_CLICKED` event, or null if none matches cleanly.
     *
     * Matches exact normalized label, primary segment before a launcher metadata separator
     * (e.g. `"Paytm, 2 notifications"`, `"PhonePe (Work)"`, `"Google Pay · 1 new notification"`),
     * or the label after a standard action prefix (`"Open Paytm"`). Never does loose substring
     * matching, so unrelated labels or folders don't false-trigger.
     */
    fun matchLabel(candidates: Iterable<CharSequence?>, labelToPkg: Map<String, String>): String? {
        if (labelToPkg.isEmpty()) return null
        for (raw in candidates) {
            val hit = matchOne(raw, labelToPkg)
            if (hit != null) return hit
        }
        return null
    }

    private fun matchOne(raw: CharSequence?, labelToPkg: Map<String, String>): String? {
        if (raw.isNullOrBlank()) return null
        val norm = normalize(raw)
        if (norm.isEmpty()) return null
        labelToPkg[norm]?.let { return it }
        primarySegment(norm)?.let { seg -> labelToPkg[seg]?.let { return it } }
        // Multi-line launcher labels/accessibility descriptions (e.g. "Mashreq\nBanking"): check the first line before
        // whitespace normalization collapsed the newline into a space.
        val nl = raw.indexOf('\n')
        if (nl > 0) {
            val firstLine = normalize(raw.subSequence(0, nl))
            if (firstLine.isNotEmpty()) {
                labelToPkg[firstLine]?.let { return it }
                primarySegment(firstLine)?.let { seg -> labelToPkg[seg]?.let { return it } }
            }
        }
        for (prefix in ACTION_PREFIXES) {
            if (norm.startsWith(prefix)) {
                val rest = norm.substring(prefix.length).trim()
                if (rest.isEmpty()) continue
                labelToPkg[rest]?.let { return it }
                primarySegment(rest)?.let { seg -> labelToPkg[seg]?.let { return it } }
            }
        }
        return null
    }

    private fun primarySegment(norm: String): String? {
        var cut = -1
        for (sep in META_SEPARATORS) {
            val idx = norm.indexOf(sep)
            if (idx > 0 && (cut < 0 || idx < cut)) cut = idx
        }
        if (cut <= 0) return null
        return norm.substring(0, cut).trim().ifEmpty { null }
    }
}
