package dev.secrettunnel.android

import org.junit.Assert.*
import org.junit.Test

class ResumePolicyTest {
    @Test fun eightHoursWithoutMonitorIsHandledOnceOnWake() {
        val policy = ResumePolicy()
        policy.connected(0, false)
        val morning = 8 * 60 * 60 * 1000L
        val event = policy.observe(morning, false, true)!!
        assertEquals(ResumePolicy.Cause.MONITOR_PAUSE, event.cause)
        assertEquals(morning, event.durationMs)
        policy.completed(morning)
        assertNull(policy.observe(morning + 1000, false, true))
    }

    @Test fun normalScreenOffAndIdleConnectionsDoNotCauseRestarts() {
        val policy = ResumePolicy()
        policy.connected(0, false)
        for (now in 1000L..7_200_000L step 1000) {
            assertNull(policy.observe(now, false, false))
            policy.completed(now)
        }
        assertNull(policy.observe(7_201_000, false, true))
    }

    @Test fun dozeMaintenanceWindowsWaitForTheUserOrCharger() {
        val policy = ResumePolicy()
        policy.connected(0, false)
        policy.observe(1000, true, false)
        policy.completed(1000)
        repeat(5) { window ->
            val now = (window + 1) * 600_000L
            assertNull(policy.observe(now, false, false))
            policy.completed(now)
            assertNull(policy.observe(now + 1000, true, false))
            policy.completed(now + 1000)
        }
        val wake = 4_000_000L
        assertNotNull(policy.observe(wake, false, true))
        policy.completed(wake)
        assertNull(policy.observe(wake + 1000, false, true))
    }

    @Test fun dozeExitIsDetectedEvenWhenTheMonitorKeepsRunning() {
        val policy = ResumePolicy()
        policy.connected(0, false)
        for (now in 1000L..120_000L step 1000) {
            assertNull(policy.observe(now, true, false))
            policy.completed(now)
        }
        val event = policy.observe(121_000, false, true)!!
        assertEquals(ResumePolicy.Cause.ANDROID_IDLE, event.cause)
        assertEquals(120_000L, event.durationMs)
    }

    @Test fun aFreshConnectionDiscardsAnOldPendingWake() {
        val policy = ResumePolicy()
        policy.connected(0, false)
        assertNull(policy.observe(120_000, false, false))
        policy.connected(121_000, false)
        assertNull(policy.observe(122_000, false, true))
    }

    @Test fun slowSshStartupIsNotMistakenForSleep() {
        val policy = ResumePolicy()
        assertNull(policy.observe(0, false, true))
        policy.completed(120_000)
        assertNull(policy.observe(121_000, false, true))
    }

    @Test fun aShortDozeDoesNotDiscardTheConnection() {
        val policy = ResumePolicy()
        policy.connected(0, false)
        assertNull(policy.observe(1000, true, false))
        policy.completed(1000)
        assertNull(policy.observe(60_000, false, true))
    }
}
