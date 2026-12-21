package dev.secrettunnel.android

import android.content.Intent
import android.net.VpnService
import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File

/** Explicit opt-in. Never use a production or an existing .testbuild profile. */
class ProtectionLabTest {
    @Test fun guardedSession() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        val mode = InstrumentationRegistry.getArguments().getString("protectionCase")
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab" &&
            mode in setOf("missing", "ready", "badPin"))
        fun await(check: () -> Boolean) {
            val end = SystemClock.elapsedRealtime() + 60000
            while (!check() && SystemClock.elapsedRealtime() < end) SystemClock.sleep(100)
            assertTrue("Lab condition timed out", check())
        }
        if (mode != "missing") {
            val server = SettingsStore(ctx).server("emulator-test")
            require(server?.host == "127.0.0.1" && server.port == 32401)
            require(SettingsStore(ctx).backupServerId == null)
        }
        VpnService.prepare(ctx)?.let { request ->
            // The system VPN dialog needs a calling Activity for attribution.
            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                scenario.onActivity { it.startActivityForResult(request, 32010) }
                await { VpnService.prepare(ctx) == null }
            }
        }
        val store = SettingsStore(ctx)
        store.packages = setOf("dev.secrettunnel.probe")
        store.protectedPackages = store.packages
        store.verifyProxy = false
        if (mode == "missing") assertTrue(runCatching { store.snapshot() }.isFailure)
        if (mode == "badPin") {
            val scoped = SettingsStore(ctx, "emulator-test")
            scoped.fingerprint = "SHA256:" + "A".repeat(43)
        }
        val state = File(ctx.filesDir,"lab-state")
        val stop = File(ctx.filesDir,"lab-stop")
        stop.delete()
        state.delete()
        fun service(action: String) = Intent(ctx, TunnelVpnService::class.java).setAction(action)
        ctx.startForegroundService(service(TunnelVpnService.ACTION_CONNECT))
        try {
            await { TunnelVpnService.phase.startsWith("Ошибка") || TunnelVpnService.phase == "Работает" }
            val ready = mode == "ready"
            val observed = when {
                !TunnelVpnService.active -> "released"
                TunnelVpnService.interceptionActive -> "ready"
                else -> "guard"
            }
            state.writeText(observed)
            await { stop.exists() }
            assertTrue("Guard released", TunnelVpnService.active)
            assertEquals(1, TunnelVpnService.protectedCount)
            assertEquals(ready, TunnelVpnService.interceptionActive)
            val status = TunnelApi.status()
            assertEquals(ready, status.running)
            if (mode == "badPin") {
                assertTrue("Expected a specific rejection of the server key",
                    status.snapshot.error == DriveErrorCode.HOST_KEY_REJECTED ||
                        status.details.optString("error").contains("rejected the server host key"))
            }
        } finally {
            if (TunnelVpnService.active) {
                ctx.startService(service(TunnelVpnService.ACTION_STOP))
                await { !TunnelVpnService.active }
            }
        }
    }
}
