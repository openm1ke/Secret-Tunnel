package dev.secrettunnel.android

import android.content.Intent
import android.net.VpnService
import android.os.PowerManager
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File

/** Opt-in isolated VPN. The host controls Doze, transports and a second UID for echo. */
class VpnSleepTest {
    @Test fun guardedWake() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab" &&
            InstrumentationRegistry.getArguments().getString("sleepFixture") == "true")
        check(!TunnelVpnService.active && VpnService.prepare(ctx) == null)
        val store = SettingsStore(ctx)
        store.packages = setOf("dev.secrettunnel.probe")
        store.protectedPackages = store.packages
        store.verifyProxy = false
        val session = store.snapshot()
        val primary = session.route.single().profile
        require(primary.host == "127.0.0.1" && primary.port == 32401 && session.backupRoute == null)
        val pm = ctx.getSystemService(PowerManager::class.java)
        val events = File(ctx.filesDir, "sleep-events")
        val stop = File(ctx.filesDir, "sleep-stop")
        events.delete()
        stop.delete()
        fun service(action: String) = Intent(ctx, TunnelVpnService::class.java).setAction(action)
        val start = SystemClock.elapsedRealtime()
        ctx.startForegroundService(service(TunnelVpnService.ACTION_CONNECT))
        try {
            var previous = ""
            var connected = false
            var idle = false
            while (!stop.exists()) {
                check(SystemClock.elapsedRealtime() - start < 200_000)
                val forwarding = TunnelVpnService.interceptionActive
                val sleeping = pm.isDeviceIdleMode
                val live = TunnelApi.status(monitor = true)
                connected = connected || forwarding
                idle = idle || sleeping
                if (connected) check(TunnelVpnService.active && TunnelVpnService.protectedCount == 1)
                val row = "${pm.isInteractive} $sleeping ${live.running} $forwarding " +
                    "${live.snapshot.generation} ${TunnelVpnService.phase}"
                if (row != previous) {
                    events.appendText("${SystemClock.elapsedRealtime()} $row\n")
                    previous = row
                }
                SystemClock.sleep(250)
            }
            check(idle && connected && !pm.isDeviceIdleMode)
            check(TunnelVpnService.interceptionActive && TunnelApi.status().running)
        } finally {
            ctx.startService(service(TunnelVpnService.ACTION_STOP))
            val deadline = SystemClock.elapsedRealtime() + 5000
            while (TunnelVpnService.active && SystemClock.elapsedRealtime() < deadline) SystemClock.sleep(100)
            check(!TunnelVpnService.active)
        }
    }
}
