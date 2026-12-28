package dev.secrettunnel.android

import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File

class TvSenderTest {
    @Test fun sendLocalFixture() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(context.packageName == "dev.secrettunnel.android.protectionlab")
        assumeTrue(InstrumentationRegistry.getArguments().getString("tvSender") == "true")
        val fixture = File(context.cacheDir,"test-tv-request")
        val token = fixture.readText()
        check(fixture.delete())
        // No real profile or device key is used by this transport-only test.
        TvPairing.scan(token).send("secrettunnel://pair#stp1.test-only","0000-0000-0000-0000-0000")
    }
}
