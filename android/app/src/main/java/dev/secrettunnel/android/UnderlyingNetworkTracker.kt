package dev.secrettunnel.android

/** Physical default-network transitions, independent of VPN interface lifetime. */
internal class UnderlyingNetworkTracker<N : Any>(private val settleMs: Long = 750) {
    enum class Action { READY, WAIT, OFFLINE, RECONNECT }
    class Link<N>(val network: N, val availableAt: Long)
    private var current: Link<N>? = null
    private var connected: Link<N>? = null

    private class Sources {
        private var original = emptySet<String>()
        private var candidate: Set<String>? = null
        private var since = 0L

        fun pending() = candidate != null

        fun reset(addresses: Set<String>) {
            original = addresses
            candidate = null
        }

        fun replacement(addresses: Set<String>, online: Boolean, now: Long, settleMs: Long): Long? {
            // Ignore empty snapshots and IPv6 privacy address additions. Loss
            // of a family is meaningful if the other family remains available.
            if (original.isEmpty()) original = addresses
            if (!online || original.isEmpty() || original.any { it in addresses }) {
                candidate = null
            } else if (candidate != addresses) {
                candidate = addresses
                since = now
            } else if (now - since >= settleMs) return since
            return null
        }
    }

    private val v4 = Sources()
    private val v6 = Sources()

    @Synchronized fun available(network: N, now: Long, addresses: Set<String> = emptySet()): Boolean {
        // Only numeric LinkAddresses enter here. A stable IPv4 address must
        // not hide a changed IPv6 path on the same Android network handle.
        val ipv4 = addresses.filterTo(mutableSetOf()) { ':' !in it }
        val ipv6 = addresses - ipv4
        val since = if (current?.network != network) now else {
            val changed4 = v4.replacement(ipv4, addresses.isNotEmpty(), now, settleMs)
            val changed6 = v6.replacement(ipv6, addresses.isNotEmpty(), now, settleMs)
            changed4 ?: changed6 ?: return false
        }
        current = Link(network, since)
        v4.reset(ipv4)
        v6.reset(ipv6)
        return true
    }
    @Synchronized fun lost(network: N): Boolean {
        if (current?.network != network) return false
        current = null
        return true
    }
    @Synchronized fun currentLink(): Link<N>? = current
    @Synchronized fun connectedOn(link: Link<N>, publish: () -> Unit = {}): Boolean {
        if (link !== current) return false
        connected = link
        publish()
        return true
    }
    // When stopping the old transport takes part of the settle window,
    // resume at its original deadline instead of adding another whole poll.
    @Synchronized fun pollDelay(link: Link<N>?, polledAt: Long, now: Long, normal: Long): Long {
        if (link !== current) return 0
        if (link == null || link === connected || polledAt - link.availableAt >= settleMs) return normal
        return (settleMs - (now - link.availableAt)).coerceIn(0L, normal)
    }

    // Default-network callbacks trigger an immediate reconciliation. Keep a
    // watchdog for missed callbacks, and confirm a possible address replacement
    // promptly even if Android never sends a second LinkProperties event.
    @Synchronized fun watchDelay(): Long {
        if (current == null || current !== connected || v4.pending() || v6.pending()) return 1_000L
        return 5_000L
    }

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
