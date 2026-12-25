package com.shazan.airbridge.connection.pairing

import org.junit.Assert.assertEquals
import org.junit.Test

class StaleDevicesTest {
    private fun peer(id: String, name: String = "V2404", hw: String? = null, lastSeen: Long = 0L) =
        PairedPeer(id = id, name = name, plat = "android", via = "lan", lastHost = null, lastPort = 0, hw = hw, lastSeen = lastSeen)

    @Test fun aReinstalledDeviceReplacesItsEarlierEntries() {
        val paired = listOf(peer("old1", hw = "H"), peer("old2", hw = "H"), peer("new", hw = "H"))
        assertEquals(listOf("old1", "old2"), StaleDevices.superseded("new", "H", paired, emptySet()))
    }

    @Test fun twoDevicesWithTheSameNameAreBothKept() {
        val paired = listOf(peer("a", "My phone", hw = "H1"), peer("b", "My phone", hw = "H2"))
        assertEquals(emptyList<String>(), StaleDevices.superseded("b", "H2", paired, emptySet()))
    }

    @Test fun entriesWithoutAFingerprintAreNeverGuessedAt() {
        val paired = listOf(peer("legacy"), peer("new", hw = "H"))
        assertEquals(emptyList<String>(), StaleDevices.superseded("new", "H", paired, emptySet()))
        assertEquals(emptyList<String>(), StaleDevices.superseded("new", null, paired, emptySet()))
    }

    @Test fun anEntryThatIsConnectedRightNowIsLeftAlone() {
        val paired = listOf(peer("other-install", hw = "H"), peer("new", hw = "H"))
        assertEquals(emptyList<String>(), StaleDevices.superseded("new", "H", paired, setOf("other-install")))
    }

    @Test fun anEntrySavedUnderTheDevicesOlderFingerprintIsAnEarlierInstallToo() {
        // A phone that moved to a new fingerprint (and an entry left from a build signed with another key) still matches.
        val paired = listOf(peer("old", "Shazan's Mobile", hw = "OLD"), peer("other", hw = "X"), peer("new", hw = "NEW"))
        assertEquals(listOf("old"), StaleDevices.superseded("new", "NEW", paired, emptySet(), also = listOf("OLD")))
    }

    @Test fun unknownLastSeenNeverExpires() {
        val now = 1_800_000_000_000L
        val paired = listOf(peer("legacy", lastSeen = 0L))
        assertEquals(emptyList<String>(), StaleDevices.expired(paired, emptySet(), now))
    }

    @Test fun peerSeenLessThanThirtyDaysAgoStays() {
        val dayMs = 86_400_000L
        val now = 1_800_000_000_000L
        val paired = listOf(
            peer("fresh", lastSeen = now - 5 * dayMs),
            peer("almost", lastSeen = now - (30 * dayMs - 1L)),
        )
        assertEquals(emptyList<String>(), StaleDevices.expired(paired, emptySet(), now))
    }

    @Test fun peerInactiveThirtyDaysOrMoreExpires() {
        val dayMs = 86_400_000L
        val now = 1_800_000_000_000L
        val paired = listOf(
            peer("exact", lastSeen = now - 30 * dayMs),
            peer("older", lastSeen = now - 45 * dayMs),
            peer("recent", lastSeen = now - 10 * dayMs),
        )
        assertEquals(listOf("exact", "older"), StaleDevices.expired(paired, emptySet(), now))
    }

    @Test fun connectedPeerNeverExpiresEvenWhenOld() {
        val dayMs = 86_400_000L
        val now = 1_800_000_000_000L
        val paired = listOf(
            peer("connected-old", lastSeen = now - 60 * dayMs),
            peer("offline-old", lastSeen = now - 60 * dayMs),
        )
        assertEquals(listOf("offline-old"), StaleDevices.expired(paired, setOf("connected-old"), now))
    }
}
