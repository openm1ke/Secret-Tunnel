package dev.secrettunnel.android

import android.content.Intent
import android.net.VpnService
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File

/** Two independent pinned loopback relays. The host stalls them and checks echo by UID. */
class VpnStallTest {
    @Test fun guardedFailover() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        val args = InstrumentationRegistry.getArguments()
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab" &&
            args.getString("stallFixture") == "true")
        check(!TunnelVpnService.active && VpnService.prepare(ctx) == null)
        val store = SettingsStore(ctx)
        val backup = File(ctx.filesDir, "reserve.json")
        val key = File(ctx.filesDir, "reserve.key")
        if (backup.exists()) {
            try {
                val config = JSONObject(backup.readText())
                require(config.getString("host") == "127.0.0.1" && config.getInt("port") == 32402)
                val pin = config.getString("fingerprint")
                require(isTrustedSshPin(pin))
                store.saveServer(ServerProfile("reserve", "QA reserve", "127.0.0.1", 32402, config.getString("user")))
                val scoped = SettingsStore(ctx, "reserve")
                scoped.fingerprint = pin
                val bytes = key.readBytes()
                try { scoped.importKey(bytes) } finally { bytes.fill(0) }
                store.backupServerId = "reserve"
            } finally {
                key.delete()
                backup.delete()
            }
        }
        store.packages = setOf("dev.secrettunnel.probe")
        store.protectedPackages = store.packages
        store.verifyProxy = false
        val session = store.snapshot()
        val primary = session.route.single().profile
        require(primary.host == "127.0.0.1" && primary.port == 32401)
        val reserve = requireNotNull(session.backupRoute).single().profile
        require(reserve.host == "127.0.0.1" && reserve.port == 32402)
        val log = File(ctx.filesDir, "stall-events")
        val stop = File(ctx.filesDir, "stall-stop")
        log.delete()
        stop.delete()
        fun service(action: String) = Intent(ctx, TunnelVpnService::class.java).setAction(action)
        val manual = args.getString("manualReturn") == "true"
        val restart = File(ctx.filesDir, "stall-restart")
        restart.delete()
        fun stopService() {
            ctx.startService(service(TunnelVpnService.ACTION_STOP))
            val deadline = SystemClock.elapsedRealtime() + 5000
            while (TunnelVpnService.active && SystemClock.elapsedRealtime() < deadline) SystemClock.sleep(100)
            check(!TunnelVpnService.active)
        }
        val start = SystemClock.elapsedRealtime()
        ctx.startForegroundService(service(TunnelVpnService.ACTION_CONNECT))
        var previous = ""
        val routes = mutableListOf<String>()
        var restarting = false
        try {
            while (!stop.exists()) {
                check(SystemClock.elapsedRealtime() - start < 155_000)
                val active = TunnelVpnService.interceptionActive
                val target = when (TunnelVpnService.routeTarget.singleOrNull()) {
                    primary.name -> "A"
                    reserve.name -> "B"
                    else -> "-"
                }
                val state = "$target $active ${TunnelVpnService.phase}"
                if (state != previous) {
                    log.appendText("${System.currentTimeMillis()} $state\n")
                    previous = state
                }
                if (active && target != "-" && routes.lastOrNull() != target) routes.add(target)
                if (restarting && active) restarting = false
                if (routes.isNotEmpty() && !restarting)
                    check(TunnelVpnService.active && TunnelVpnService.protectedCount == 1)
                if (manual && !restarting && restart.delete()) {
                    check(active && routes == listOf("B"))
                    stopService()
                    restarting = true
                    ctx.startForegroundService(service(TunnelVpnService.ACTION_CONNECT))
                }
                SystemClock.sleep(120)
            }
            check(TunnelVpnService.interceptionActive && TunnelApi.status().running)
            val expected = if (manual) listOf("B", "A") else listOf("A", "B", "A")
            check(routes == expected) { "Observed routes $routes" }
        } finally {
            stopService()
        }
    }
}
