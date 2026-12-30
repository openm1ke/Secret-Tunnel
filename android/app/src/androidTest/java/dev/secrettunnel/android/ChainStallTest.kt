package dev.secrettunnel.android

import android.content.Intent
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.DataInputStream
import java.io.File
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Socket
import java.security.SecureRandom

/** USB loopback fixture. No VpnService, stored profiles or production keys. */
class ChainStallTest {
    private val random = SecureRandom()

    private fun echo(): Boolean = try {
        Socket().use { socket ->
            socket.soTimeout = 800
            socket.connect(InetSocketAddress("127.0.0.1", 13094), 800)
            val output = socket.getOutputStream()
            val input = DataInputStream(socket.getInputStream())
            output.write(byteArrayOf(5, 1, 0))
            check(input.readUnsignedShort() == 0x0500)
            // TCP CONNECT to the exit VM's private echo server, port 32010.
            output.write(byteArrayOf(5, 1, 0, 1, 127, 0, 0, 1, 125, 10))
            val response = ByteArray(10)
            input.readFully(response)
            if (response[1].toInt() != 0) return@use false
            val nonce = ByteArray(24).also { random.nextBytes(it) }
            output.write(nonce)
            val received = ByteArray(24)
            input.readFully(received)
            nonce.contentEquals(received)
        }
    } catch (_: IOException) { false }

    @Test fun activeChain() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val ctx = instrumentation.targetContext
        val mode = InstrumentationRegistry.getArguments().getString("chainCase")
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab" &&
            mode in setOf("pause", "stall", "badPin"))
        check(!TunnelVpnService.active)
        val key = File(ctx.filesDir, "chain.key")
        val fixture = File(ctx.filesDir, "chain.json")
        val events = File(ctx.filesDir, "chain-events")
        val start = SystemClock.elapsedRealtime()
        fun now() = SystemClock.elapsedRealtime() - start
        fun event(name: String) {
            events.appendText(JSONObject().put("event", name).put("ms", now()).toString() + "\n")
        }
        // Some devices freeze background instrumentation even on USB power.
        val activity = instrumentation.startActivitySync(Intent(ctx, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
        instrumentation.runOnMainSync { activity.window.decorView.keepScreenOn = true }
        try {
            val f = JSONObject(fixture.readText())
            fun hop(port: Int) = JSONObject().put("name", "lab").put("host", "127.0.0.1")
                .put("port", port).put("user", f.getString("user")).put("key_path", key.path)
                .put("host_key_sha256", f.getString("pin"))
            val chain = hop(22).put("ssh_jumps", JSONArray().put(hop(f.getInt("entry"))))
                .put("socks_port", 13094).put("new_session", true)
            val protector = TunnelApiBridgeTest.LoopbackProtector()
            NativeBridge.configureFailover(true)
            TunnelApi.start(chain.toString(), protector)
            val initial = TunnelApi.status()
            assertEquals(2, initial.details.getJSONObject("ssh_security").getJSONArray("hops").length())
            assertTrue(echo())
            event("primary_data")
            val deadline = now() + 85_000
            var missed = false
            while (now() < deadline) {
                val status = TunnelApi.status()
                if (!status.running) {
                    event(status.snapshot.error?.wire ?: "unknown")
                    assertNotEquals("pause", mode)
                    assertEquals(CoreErrorCode.TRANSPORT_HEARTBEAT_TIMEOUT, status.snapshot.error)
                    assertTrue(RouteProbePolicy.shouldSwitchAfterTimeout(status.snapshot, true, true, true))
                    assertEquals(1, NativeBridge.failoverEvent(NativeBridge.ESTABLISHED_HEARTBEAT_TIMEOUT, now(), true))
                    TunnelApi.stop()
                    event("retired")
                    val backup = hop(f.getInt("backup")).put("socks_port", 13094)
                    if (mode == "badPin") {
                        backup.put("host_key_sha256", "SHA256:" + "A".repeat(43))
                        val failure = runCatching { TunnelApi.start(backup.toString(), protector) }.exceptionOrNull()
                        assertEquals(CoreErrorCode.HOST_KEY_REJECTED, (failure as? DriveFailure)?.code)
                        assertFalse(TunnelApi.status().running)
                        assertFalse(echo())
                        event("pin_rejected")
                    } else {
                        TunnelApi.start(backup.toString(), protector)
                        assertTrue(echo())
                        event("backup_data")
                    }
                    return
                }
                val delivered = echo()
                event(if (delivered) "echo" else "miss")
                if (!delivered) missed = true
                if (missed && delivered) {
                    assertEquals("pause", mode)
                    assertEquals(initial.snapshot.generation, TunnelApi.status().snapshot.generation)
                    event("same_generation")
                    return
                }
                Thread.sleep(200)
            }
            fail("No conclusive recovery before deadline")
        } finally {
            key.delete()
            fixture.delete()
            TunnelApi.stop()
            event("stopped")
            instrumentation.runOnMainSync { activity.finish() }
        }
    }
}
