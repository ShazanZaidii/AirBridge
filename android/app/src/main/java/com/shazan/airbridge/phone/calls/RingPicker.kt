package com.shazan.airbridge.phone.calls

/**
 * One ring across every computer (PROTOCOL §13.5 "One computer rings"). Each computer still decides with its own Smart
 * rules whether it *would* ring (the user at it, the phone near, its Focus / DND) and tells the phone in
 * `call_ring_claim`; the phone, the one device connected to all of them, picks exactly one: the computer used most
 * recently (input within 10 s first), then the nearer one. The call still shows on every device.
 *
 * Only in the first [START_WINDOW_MS] can the pick move to another computer (a ring that starts later feels broken);
 * after that the computer ringing keeps it until it withdraws (the user picked up the phone, or silenced it there).
 * Pure: the caller feeds claims and the clock, and sends what [pick] returns.
 */
class RingPicker {
    data class Claim(val wants: Boolean, val inputMs: Long?, val near: Boolean)

    private var callId: String? = null
    private var startedAt = 0L
    private val claims = linkedMapOf<String, Claim>()
    var winner: String? = null
        private set

    /** A claim from [peer] for call [id] at [now] (ms). Returns true when the pick changed. */
    fun claim(id: String, peer: String, c: Claim, now: Long): Boolean {
        if (id != callId) { callId = id; startedAt = now; claims.clear(); winner = null }
        claims[peer] = c
        return repick(now)
    }

    /** A computer went away mid-ring. */
    fun gone(peer: String, now: Long): Boolean {
        if (claims.remove(peer) == null) return false
        return repick(now)
    }

    /** The call stopped ringing or ended. */
    fun reset() { callId = null; claims.clear(); winner = null }

    fun isCall(id: String) = id == callId

    private fun repick(now: Long): Boolean {
        val before = winner
        val keep = winner?.let { claims[it]?.wants == true } == true
        winner = when {
            now - startedAt <= START_WINDOW_MS -> best()
            keep -> winner
            else -> null // the one ringing withdrew late: nobody starts now
        }
        return winner != before
    }

    private fun best(): String? = claims.entries.filter { it.value.wants }
        .sortedWith(compareBy<Map.Entry<String, Claim>>(
            { if ((it.value.inputMs ?: Long.MAX_VALUE) < AT_COMPUTER_MS) 0 else 1 },
            { it.value.inputMs ?: Long.MAX_VALUE },
            { if (it.value.near) 0 else 1 },
            { it.key },
        )).firstOrNull()?.key

    /** Peers that claimed for the current call (each gets told whether it rings). */
    fun claimants(): Set<String> = claims.keys.toSet()

    companion object {
        const val START_WINDOW_MS = 3_000L
        const val AT_COMPUTER_MS = 10_000L
    }
}
