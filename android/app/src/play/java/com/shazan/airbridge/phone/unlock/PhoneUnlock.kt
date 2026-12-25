package com.shazan.airbridge.phone.unlock

import android.content.Context
import org.json.JSONObject

/**
 * Play build: "Unlock with a computer's fingerprint" (§16) is not part of this distribution. This stub satisfies the
 * shared entry points (hello caps, peer and message routing) with no-ops, so none of the vault, replay or
 * lock-reading code is compiled in. The full implementation lives in the `sideload` source set.
 */
object PhoneUnlock {
    /** No unlock capability is advertised, so no computer ever offers to open this phone. */
    val caps: List<String> = emptyList()

    fun init(ctx: Context) {}
    fun onMessage(peerId: String, m: JSONObject) {}
    fun onPeerReady(peerId: String) {}
    fun onPeerGone(peerId: String) {}
    fun onPeerForgotten(peerId: String) {}
    fun onCrossedIn(peerId: String) {}
}
