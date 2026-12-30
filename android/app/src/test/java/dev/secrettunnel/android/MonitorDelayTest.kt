package dev.secrettunnel.android

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MonitorDelayTest {
    @Test fun onlyStableScreenOffForwardingCanUseTheSlowerWatchdog() {
        assertTrue(canSlowMonitor(1000, true, 0, false, false, false))
        assertFalse(canSlowMonitor(1000, true, 0, false, true, false))
        assertFalse(canSlowMonitor(1000, false, 0, false, false, false))
        assertFalse(canSlowMonitor(1000, true, 0, false, false, true))
        assertFalse(canSlowMonitor(1000, true, 1, false, false, false))
        assertFalse(canSlowMonitor(1000, true, 0, true, false, false))
        assertFalse(canSlowMonitor(50, true, 0, false, false, false))
    }
}
