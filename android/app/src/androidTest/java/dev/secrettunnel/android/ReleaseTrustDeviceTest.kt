package dev.secrettunnel.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.Assume.assumeTrue
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class ReleaseTrustDeviceTest {
    @Test fun signedAgentInstallsAndTamperingIsRejectedBeforeSsh() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(android.os.Build.MODEL.contains("sdk", ignoreCase=true))
        val fixture = File(context.filesDir,"agent-trust-fixture.json")
        assumeTrue("Supply an isolated OpenSSH fixture",fixture.isFile)
        val key = File(context.filesDir,"agent-trust-bootstrap.key")
        val archive = File(context.filesDir,"agent-trust-fixture.tar.gz")
        try {
            val config = JSONObject(fixture.readText()).put("key_path",key.path)
            val version = config.getString("version")
            val installed = JSONObject(NativeBridge.manageAgent(config.toString(),version,archive.path))
            assertFalse(installed.toString(),installed.has("error"))
            assertEquals(version,installed.getString("version"))
            archive.appendBytes(byteArrayOf(1))
            config.put("port",1)
            val rejected = JSONObject(NativeBridge.manageAgent(config.toString(),version,archive.path))
            assertTrue(rejected.toString(),rejected.optString("error").contains("изменён или повреждён"))
        } finally { key.delete(); fixture.delete(); ReleaseUpdates.removeDownload(archive) }
    }

    @Test fun signedEvidenceIsRequiredAgainAtInstallation() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val assets = instrumentation.context.assets
        val sums = assets.open("SHA256SUMS.txt").bufferedReader().use { it.readText() }
        val signature = assets.open("SHA256SUMS.txt.sig").bufferedReader().use { it.readText() }
        val name = "SecretTunnel-0.0.0-security-fixture.txt"
        assertTrue(JSONObject(NativeBridge.verifyRelease(sums, signature, "0.0.0")).has("digests"))
        assertTrue(JSONObject(NativeBridge.verifyRelease(sums, "{}", "0.0.0")).has("error"))
        assertTrue(JSONObject(NativeBridge.verifyRelease(sums, signature, "0.0.1")).has("error"))
        val file = File.createTempFile("release-trust-", ".bin", instrumentation.targetContext.cacheDir)
        try {
            file.writeBytes(assets.open(name).use { it.readBytes() })
            ReleaseUpdates.evidenceFiles(file).zip(listOf(sums, signature)).forEach { (path, text) -> path.writeText(text) }
            ReleaseUpdates.verifyFile(file, "0.0.0", name)
            file.writeText("tampered")
            assertThrows(IllegalArgumentException::class.java) { ReleaseUpdates.verifyFile(file,"0.0.0",name) }
        } finally { ReleaseUpdates.removeDownload(file) }
    }
}
