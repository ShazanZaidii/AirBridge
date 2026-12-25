package com.shazan.airbridge.connection.pairing

/**
 * Old entries for a device that was reinstalled. A device gets a new id on every install, so the paired list would keep
 * one dead entry per reinstall. Names can't tell them apart (a person can own two devices with the same name), but the
 * hardware fingerprint can: it is the same for one physical device and different for any other.
 */
object StaleDevices {
    /**
     * The ids of paired entries that are the same physical device as the one that just connected as [currentId] with
     * fingerprint [hw], under an older install. Entries that are connected right now are never touched (two installs
     * of the app can legitimately run on one device at once), and neither is anything without a fingerprint.
     */
    fun superseded(currentId: String, hw: String?, paired: List<PairedPeer>, connected: Set<String>, also: List<String> = emptyList()): List<String> {
        val mine = (listOfNotNull(hw) + also).filter { it.isNotBlank() }.toSet()
        if (mine.isEmpty()) return emptyList()
        return paired.filter { it.id != currentId && it.hw != null && it.hw in mine && it.id !in connected }.map { it.id }
    }

    private const val DAY_MS = 86_400_000L

    /**
     * Ids of non-connected peers whose [PairedPeer.lastSeen] is known (> 0) and at least [days] old.
     * Peers with `lastSeen == 0L` (unknown/pre-migration) or currently connected never expire.
     */
    fun expired(peers: Collection<PairedPeer>, connectedIds: Set<String>, nowMs: Long, days: Int = 30): List<String> {
        val cutoff = days.toLong() * DAY_MS
        return peers.filter { it.id !in connectedIds && it.lastSeen > 0L && nowMs - it.lastSeen >= cutoff }.map { it.id }
    }
}
