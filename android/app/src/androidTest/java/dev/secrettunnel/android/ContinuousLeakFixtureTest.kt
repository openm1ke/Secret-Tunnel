package dev.secrettunnel.android

import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test
import org.junit.Assert.*
import org.junit.Assume.assumeTrue

/** Fresh isolated test install only. Keys are imported by the pinned fixture importer. */
class ContinuousLeakFixtureTest {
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
        assertEquals(store.packages,store.protectedPackages)
        assertTrue(SettingsStore(ctx,"emulator-test").fingerprint.startsWith("SHA256:"))
    }
}
