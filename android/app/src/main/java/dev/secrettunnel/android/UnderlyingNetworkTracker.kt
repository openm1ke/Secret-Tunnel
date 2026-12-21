package dev.secrettunnel.android

/** Physical default-network transitions, independent of VPN interface lifetime. */
internal class UnderlyingNetworkTracker<N : Any>(private val settleMs: Long = 750) {
    enum class Action { READY, WAIT, OFFLINE, RECONNECT }
    class Link<N>(val network: N, val availableAt: Long)
    private var current: Link<N>? = null
    private var connected: Link<N>? = null

    private var sources = emptySet<String>()
    private var candidate = emptySet<String>()
    private var candidateAt = 0L

    @Synchronized fun available(network: N, now: Long, ipv4: Set<String> = emptySet()): Boolean {
        if (current?.network != network) {
            current = Link(network, now)
            sources = ipv4.toSet()
            candidate = emptySet()
            return true
        }
        // DNS changes, address additions and incomplete DHCP snapshots alone
        // do not invalidate an established socket. Confirm a disjoint set twice.
        if (sources.isEmpty()) sources = ipv4.toSet()
        if (ipv4.isEmpty() || sources.any { it in ipv4 }) {
            candidate = emptySet()
            return false
        }
        if (candidate != ipv4) {
            candidate = ipv4.toSet()
            candidateAt = now
            return false
        }
        if (now - candidateAt < settleMs) return false
        current = Link(network, candidateAt)
        sources = candidate
        candidate = emptySet()
        return true
    }
    @Synchronized fun lost(network: N): Boolean {
        if (current?.network != network) return false
        current = null
        return true
    }
    @Synchronized fun currentLink(): Link<N>? = current
    @Synchronized fun connectedOn(link: Link<N>) { connected = link }
    @Synchronized fun action(now: Long): Action {
        val link = current ?: return Action.OFFLINE
        return when {
            link === connected -> Action.READY
            now - link.availableAt < settleMs -> Action.WAIT
            connected != null -> Action.RECONNECT
            else -> Action.READY
        }
    }
}
