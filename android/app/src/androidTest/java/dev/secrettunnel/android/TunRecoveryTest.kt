package dev.secrettunnel.android

import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.system.Os
import android.system.OsConstants
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.io.FileDescriptor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/** Exercise the real JNI reader without changing Android VPN consent or routes. */
class TunRecoveryTest {
    @Test fun onlyReusedTunSkipsQueuedUdpAndResumesAfterEmptyRead() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab")
        check(!TunnelVpnService.active)
        System.loadLibrary("hev-socks5-tunnel")
        val engine = TunnelVpnService()
        check(!engine.TProxyIsRunning())
        val config = File.createTempFile("tun-recovery", ".yml", ctx.cacheDir)
        try {
            config.writeText("""
                tunnel:
                  mtu: 1500
                  ipv4: 198.18.0.1
                socks5:
                  address: 127.0.0.1
                  port: 1080
                  udp: 'udp'
                misc:
                  task-stack-size: 65536
                  log-level: error
            """.trimIndent())
            for (reuse in listOf(false, true)) {
                val reader = FileDescriptor()
                val writer = FileDescriptor()
                Os.socketpair(OsConstants.AF_UNIX, OsConstants.SOCK_DGRAM, 0, reader, writer)
                try {
                    // HEV counts ingress before lwIP validation. Different sizes
                    // distinguish the TCP marker from either UDP family.
                    fun send(bytes: ByteArray) {
                        assertEquals(bytes.size, Os.write(writer, bytes, 0, bytes.size))
                    }
                    val udp4 = ByteArray(28).apply { this[0] = 0x45; this[9] = 17 }
                    val udp6 = ByteArray(48).apply { this[0] = 0x60; this[6] = 17 }
                    val tcp = ByteArray(40).apply { this[0] = 0x45; this[9] = 6 }
                    fun expectBytes(expected: Long) {
                        val deadline = SystemClock.elapsedRealtime() + 2000
                        while (engine.TProxyGetStats()[1] < expected && SystemClock.elapsedRealtime() < deadline)
                            SystemClock.sleep(10)
                        assertEquals(expected, engine.TProxyGetStats()[1])
                    }
                    send(udp4)
                    send(udp6)
                    send(tcp)
                    ParcelFileDescriptor.dup(reader).use { tun ->
                        assertTrue(engine.TProxyStartService(config.absolutePath, tun.fd, 0, reuse))
                        try {
                            val queued = if (reuse) 40L else 116L
                            expectBytes(queued)
                            SystemClock.sleep(50)
                            send(udp4)
                            expectBytes(queued + udp4.size)
                        } finally {
                            engine.TProxyStopService()
                        }
                    }
                } finally {
                    Os.close(writer)
                    Os.close(reader)
                }
            }
        } finally {
            config.delete()
        }
    }
}
