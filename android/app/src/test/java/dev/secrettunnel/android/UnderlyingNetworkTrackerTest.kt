package dev.secrettunnel.android

import org.junit.Assert.assertEquals
import org.junit.Test

class UnderlyingNetworkTrackerTest {
    @Test fun onlyAStableConnectedLinkSlowsTheWatchdog() {
        val tracker = UnderlyingNetworkTracker<Int>()
        val original = setOf("192.0.2.1", "2001:db8::1")
        val changed = setOf("192.0.2.1", "2001:db8::2")
        assertEquals(1000L, tracker.watchDelay())
        tracker.available(1, 0, original)
        assertEquals(1000L, tracker.watchDelay())
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(5000L, tracker.watchDelay())
        tracker.available(1, 1000, changed)
        assertEquals(1000L, tracker.watchDelay())
        tracker.available(1, 1200, original)
        assertEquals(5000L, tracker.watchDelay())
        tracker.available(1, 1300, changed)
        assertEquals(true, tracker.available(1, 1300 + tracker.watchDelay(), changed))
        assertEquals(1000L, tracker.watchDelay())
        tracker.connectedOn(tracker.currentLink()!!)
        tracker.lost(1)
        assertEquals(1000L, tracker.watchDelay())
    }

    @Test fun delayedCleanupUsesOnlyTheRemainingSettleWindow() {
        val tracker = UnderlyingNetworkTracker<Int>()
        tracker.available(1, 0)
        val first = tracker.currentLink()!!
        assertEquals(750L, tracker.pollDelay(first, 0, 0, 1000))
        assertEquals(150L, tracker.pollDelay(first, 100, 600, 1000))
        assertEquals(0L, tracker.pollDelay(first, 500, 780, 1000))
        assertEquals(1000L, tracker.pollDelay(first, 750, 760, 1000))
        tracker.connectedOn(first)
        assertEquals(1000L, tracker.pollDelay(first, 900, 920, 1000))
        tracker.available(2, 1000)
        assertEquals(0L, tracker.pollDelay(first, 900, 1020, 1000))
        assertEquals(50L, tracker.pollDelay(tracker.currentLink(), 1020, 1030, 50))
        assertEquals(UnderlyingNetworkTracker.Action.WAIT, tracker.action(1749))
        assertEquals(UnderlyingNetworkTracker.Action.RECONNECT, tracker.action(1750))
        tracker.lost(2)
        assertEquals(1000L, tracker.pollDelay(null, 1800, 1800, 1000))
    }

    @Test fun handoverIgnoresLateLossAndRepeatedCapabilitiesOfTheNewNetwork() {
        val tracker=UnderlyingNetworkTracker<Int>()
        tracker.available(1,0);tracker.connectedOn(tracker.currentLink()!!)
        tracker.available(2,1000)
        tracker.lost(1)
        tracker.available(2,1400)
        assertEquals(UnderlyingNetworkTracker.Action.WAIT,tracker.action(1500))
        assertEquals(UnderlyingNetworkTracker.Action.RECONNECT,tracker.action(1800))
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(UnderlyingNetworkTracker.Action.READY,tracker.action(1801))
    }
    @Test fun offlineDoesNotBecomeReadyAndAChangeDuringConnectIsNotForgotten() {
        val tracker=UnderlyingNetworkTracker<Int>()
        tracker.available(1,0);tracker.connectedOn(tracker.currentLink()!!)
        tracker.lost(1)
        assertEquals(UnderlyingNetworkTracker.Action.OFFLINE,tracker.action(6000))
        tracker.available(2,6001)
        val attempting = tracker.currentLink()!!
        tracker.available(3,6200)
        tracker.connectedOn(attempting)
        assertEquals(UnderlyingNetworkTracker.Action.RECONNECT,tracker.action(7000))
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(UnderlyingNetworkTracker.Action.READY,tracker.action(7001))
    }
    @Test fun returningToTheSameNetworkAfterLossRequiresANewConnection() {
        val tracker = UnderlyingNetworkTracker<Int>()
        tracker.available(1, 0)
        tracker.connectedOn(tracker.currentLink()!!)
        tracker.lost(1)
        tracker.available(1, 1000)
        assertEquals(UnderlyingNetworkTracker.Action.RECONNECT, tracker.action(1800))
    }

    @Test fun sameHandleRequiresStableDisjointAddressesAndTriggersOneRecovery() {
        val tracker = UnderlyingNetworkTracker<Int>()
        val a = setOf("192.0.2.1")
        val b = setOf("192.0.2.2")
        tracker.available(1, 0, a)
        val old = tracker.currentLink()!!
        tracker.connectedOn(old)
        assertEquals(false, tracker.available(1, 900, a + b))
        assertEquals(false, tracker.available(1, 1000, b))
        assertEquals(false, tracker.available(1, 1200, emptySet()))
        assertEquals(false, tracker.available(1, 2000, b))
        assertEquals(false, tracker.available(1, 2749, b))
        assertEquals(true, tracker.available(1, 2750, b))
        repeat(10) { assertEquals(false, tracker.available(1, 2800L + it, b)) }
        tracker.connectedOn(old)
        assertEquals(UnderlyingNetworkTracker.Action.RECONNECT, tracker.action(3000))
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(UnderlyingNetworkTracker.Action.READY, tracker.action(3001))
    }

    @Test fun lossResetsPendingReplacementAndLateLossCannotInvalidateNewNetwork() {
        val tracker = UnderlyingNetworkTracker<Int>()
        tracker.available(1, 0)
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(false, tracker.available(1, 1500, setOf("192.0.2.1")))
        assertEquals(false, tracker.available(1, 1600, setOf("192.0.2.2")))
        tracker.lost(1)
        tracker.available(2, 1700, setOf("192.0.2.2"))
        assertEquals(false, tracker.lost(1))
        assertEquals(UnderlyingNetworkTracker.Action.WAIT, tracker.action(2400))
        assertEquals(UnderlyingNetworkTracker.Action.RECONNECT, tracker.action(2450))
    }

    @Test fun dualStackReaddressIsNotMaskedByStableOtherFamily() {
        for (changeV6 in listOf(true, false)) {
            val tracker = UnderlyingNetworkTracker<Int>()
            val fixed = if (changeV6) "192.0.2.1" else "2001:db8::1"
            val old = if (changeV6) "2001:db8:1::1" else "192.0.2.2"
            val next = if (changeV6) "2001:db8:2::1" else "192.0.2.3"
            tracker.available(1, 0, setOf(fixed, old))
            tracker.connectedOn(tracker.currentLink()!!)
            assertEquals(false, tracker.available(1, 1000, setOf(fixed, old, next)))
            assertEquals(false, tracker.available(1, 1250, setOf(fixed, next)))
            assertEquals(true, tracker.available(1, 2000, setOf(fixed, next)))
            assertEquals(UnderlyingNetworkTracker.Action.RECONNECT, tracker.action(2000))
            assertEquals(false, tracker.available(1, 3000, setOf(fixed, next)))
        }
    }

    @Test fun temporaryIpv6RotationWithRetainedAddressDoesNotRestartSsh() {
        val tracker = UnderlyingNetworkTracker<Int>()
        tracker.available(1, 0, setOf("2001:db8::1", "2001:db8::2"))
        tracker.connectedOn(tracker.currentLink()!!)
        for (i in 3..9) {
            assertEquals(false, tracker.available(1, i * 1000L, setOf("2001:db8::1", "2001:db8::$i")))
        }
    }

    @Test fun lateCompletionDoesNotReplaceNewerConnection() {
        val tracker = UnderlyingNetworkTracker<Int>()
        tracker.available(1, 0)
        val stale = tracker.currentLink()!!
        tracker.available(2, 1000)
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(false, tracker.connectedOn(stale) { error("Published stale route") })
        assertEquals(UnderlyingNetworkTracker.Action.READY, tracker.action(2000))
    }

    @Test fun v4OnlyToV6OnlyAndBackOnSameHandle() {
        val tracker = UnderlyingNetworkTracker<Int>()
        val v4 = setOf("192.0.2.1")
        val v6 = setOf("2001:db8::1")
        tracker.available(1, 0, v4)
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(false, tracker.available(1, 1000, v6))
        assertEquals(true, tracker.available(1, 1750, v6))
        tracker.connectedOn(tracker.currentLink()!!)
        assertEquals(false, tracker.available(1, 2000, emptySet()))
        assertEquals(false, tracker.available(1, 3000, v4))
        assertEquals(true, tracker.available(1, 3750, v4))
    }
}
