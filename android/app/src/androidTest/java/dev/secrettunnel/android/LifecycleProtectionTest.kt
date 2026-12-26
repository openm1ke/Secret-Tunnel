package dev.secrettunnel.android

import android.content.Intent
import android.net.VpnService
import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test

/** Only a fresh lab install with VPN consent and no SSH credentials. */
class LifecycleProtectionTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private fun fixture(guarded: Boolean) {
        assumeTrue(context.packageName == "dev.secrettunnel.android.protectionlab" &&
            InstrumentationRegistry.getArguments().getString("runLifecycleLab") == "true")
        val store = SettingsStore(context)
        check(runCatching { store.snapshot() }.isFailure && !TunnelVpnService.active)
        context.packageManager.getApplicationInfo("dev.secrettunnel.probe", 0)
        assertNull("Prepare the isolated VPN first", VpnService.prepare(context))
        store.packages = setOf("dev.secrettunnel.probe")
        store.protectedPackages = if (guarded) store.packages else emptySet()
    }

    private fun send(action: String) {
        context.startService(Intent(context, TunnelVpnService::class.java).setAction(action))
    }

    private fun await(message: String, ready: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 5000
        while (!ready() && SystemClock.elapsedRealtime() < deadline) SystemClock.sleep(25)
        assertTrue(message, ready())
    }

    @Test fun managedStartHoldsSelectedUidOnProfileFailure() {
        fixture(false)
        ActivityScenario.launch(MainActivity::class.java).use {
            try {
                // Simulates the Android launch intent before isAlwaysOn catches up.
                send(VpnService.SERVICE_INTERFACE)
                await("Missing profile should keep the selected UID captured") {
                    TunnelVpnService.active && TunnelVpnService.phase == "Ошибка соединения" &&
                        TunnelVpnService.protectedCount == 1
                }
                assertFalse(TunnelVpnService.interceptionActive)
            } finally {
                send(TunnelVpnService.ACTION_STOP)
                await("Unmanaged test service did not stop") { !TunnelVpnService.active }
            }
        }
    }

    @Test fun stopThenImmediateConnectKeepsLatestRequest() {
        fixture(true)
        ActivityScenario.launch(MainActivity::class.java).use {
            try {
                send(TunnelVpnService.ACTION_CONNECT)
                await("First guard unavailable") { TunnelVpnService.phase == "Ошибка соединения" }
                instrumentation.runOnMainSync {
                    send(TunnelVpnService.ACTION_STOP)
                    send(TunnelVpnService.ACTION_CONNECT)
                }
                instrumentation.waitForIdleSync()
                SystemClock.sleep(250)
                await("New start lost to pending cleanup") {
                    TunnelVpnService.active && TunnelVpnService.phase == "Ошибка соединения" &&
                        TunnelVpnService.protectedCount == 1
                }
            } finally {
                send(TunnelVpnService.ACTION_STOP)
                await("Service did not stop") { !TunnelVpnService.active }
            }
        }
    }

    @Test fun lastStopCancelsQueuedRestart() {
        fixture(true)
        ActivityScenario.launch(MainActivity::class.java).use {
            send(TunnelVpnService.ACTION_CONNECT)
            await("Initial guard unavailable") { TunnelVpnService.phase == "Ошибка соединения" }
            instrumentation.runOnMainSync {
                send(TunnelVpnService.ACTION_STOP)
                send(TunnelVpnService.ACTION_CONNECT)
                send(TunnelVpnService.ACTION_STOP)
            }
            await("Last stop ignored") { !TunnelVpnService.active }
            instrumentation.waitForIdleSync()
            assertFalse(TunnelVpnService.interceptionActive)
            assertNull(TunnelVpnService.connectedSocksPort)
            assertEquals(0, TunnelVpnService.protectedCount)
        }
    }
}
