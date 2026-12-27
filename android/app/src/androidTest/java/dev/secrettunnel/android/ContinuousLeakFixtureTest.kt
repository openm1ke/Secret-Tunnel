package dev.secrettunnel.android

import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.json.JSONObject
import org.junit.Test
import org.junit.Assert.*
import org.junit.Assume.assumeTrue

/** Fresh isolated test install only. Keys are imported by the pinned fixture importer. */
class ContinuousLeakFixtureTest {
    /** The exit accepts only the entry IP. Its independent pin is checked
     * during the nested handshake, never by contacting the exit directly. */
    @Test fun importPinnedLabChain() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab")
        assumeTrue(InstrumentationRegistry.getArguments().getString("physicalLeakFixture") == "true")
        val plan = File(ctx.filesDir, "lab-chain.json")
        val entry = File(ctx.filesDir, "entry-test.key")
        val exit = File(ctx.filesDir, "exit-test.key")
        assumeTrue(plan.isFile)
        try {
            val store = SettingsStore(ctx)
            require(!TunnelVpnService.active && store.backupServerId == null)
            val manifest = JSONObject(plan.readText())
            // The DNS witness is only used during the outage phase.
            if (manifest.has("dns_resolver")) store.dnsResolver = manifest.getString("dns_resolver")
            fun install(id: String, key: File, jump: String?) {
                val data = manifest.getJSONObject(id)
                val pin = data.getString("fingerprint")
                val port = data.getInt("port")
                require(isTrustedSshPin(pin) && port in 1..65535)
                val host = data.getString("host")
                val user = data.getString("user")
                require(host.isNotBlank() && user.isNotBlank())
                store.saveServer(ServerProfile(id, "QA $id", host, port, user, jump))
                val scoped = SettingsStore(ctx, id)
                scoped.fingerprint = pin
                val bytes = key.readBytes()
                try { scoped.importKey(bytes) } finally { bytes.fill(0) }
            }
            install("entry", entry, null)
            install("exit", exit, "entry")
            store.saveProxy(ProxyProfile("paired", "QA", "exit", 1080))
            store.activeProxyId = "paired"
            store.packages = setOf("dev.secrettunnel.probe")
            store.protectedPackages = store.packages
            store.verifyProxy = false
            assertTrue(store.prefs.edit().commit())
            val snapshot = store.snapshot()
            assertEquals(listOf("entry", "exit"), snapshot.route.map { it.profile.id })
            assertEquals(setOf("dev.secrettunnel.probe"), snapshot.protectedPackages)
            assertNull(snapshot.backupRoute)
        } finally {
            entry.delete()
            exit.delete()
            plan.delete()
        }
    }

    /** Add a pinned entry to an already verified exit, without a direct fallback. */
    @Test fun addPhysicalEntry() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab")
        assumeTrue(InstrumentationRegistry.getArguments().getString("physicalLeakFixture") == "true")
        val fixture = File(ctx.filesDir, "entry-fixture.json")
        val key = File(ctx.filesDir, "entry-test.key")
        assumeTrue(fixture.isFile && key.isFile)
        try {
            val store = SettingsStore(ctx)
            require(!TunnelVpnService.active && store.backupServerId == null)
            val exit = requireNotNull(store.server("emulator-test"))
            require(exit.jumpServerId == null && SettingsStore(ctx, exit.id).hasKey())
            val entry = JSONObject(fixture.readText())
            val host = entry.getString("host")
            val port = entry.getInt("port")
            val pin = entry.getString("fingerprint")
            val observed = JSONObject(NativeBridge.probe(
                JSONObject().put("host", host).put("port", port).toString()))
            require(!observed.has("error") && observed.getString("fingerprint") == pin)
            val gate = ServerProfile("physical-entry", "QA entry", host, port, entry.getString("user"))
            store.saveServer(gate)
            val scoped = SettingsStore(ctx, gate.id)
            scoped.fingerprint = pin
            val bytes = key.readBytes()
            try { scoped.importKey(bytes) } finally { bytes.fill(0) }
            store.saveServer(exit.copy(jumpServerId = gate.id))
            val snapshot = store.snapshot()
            assertEquals(listOf(gate.id, exit.id), snapshot.route.map { it.profile.id })
            assertNull(snapshot.backupRoute)
            assertTrue(store.prefs.edit().commit())
        } finally {
            key.delete()
            fixture.delete()
        }
    }

    @Test fun prepareGuardedFixture() {
        val ctx=InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(ctx.packageName=="dev.secrettunnel.android.protectionlab")
        assumeTrue(InstrumentationRegistry.getArguments().getString("physicalLeakFixture")=="true")
        val store=SettingsStore(ctx)
        require(store.server("emulator-test")!=null)
        require(!TunnelVpnService.active)
        store.packages=setOf("dev.secrettunnel.probe")
        store.protectedPackages=store.packages
        store.verifyProxy=false
        // Instrumentation exits immediately. Wait for pending apply() writes
        // before a fresh process starts the service and reads its guard list.
        assertTrue(store.prefs.edit().commit())
        assertEquals(setOf("dev.secrettunnel.probe"), store.protectedPackages)
        assertEquals(store.packages,store.protectedPackages)
        assertTrue(SettingsStore(ctx,"emulator-test").fingerprint.startsWith("SHA256:"))
    }
}
