package dev.secrettunnel.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.json.JSONObject
import java.io.File

/** Explicit USB laboratory; never changes profiles, vault, VPN or production keys. */
@RunWith(AndroidJUnit4::class)
class DotDeviceTest {
    @Test fun encryptedKeyAndRealSshDotAgent() {
        val instrumentation=InstrumentationRegistry.getInstrumentation()
        assumeTrue(InstrumentationRegistry.getArguments().getString("runDotLab")=="true")
        assumeTrue("Do not disturb a live test VPN",!TunnelVpnService.active)
        val context=instrumentation.targetContext
        val fixture=File(context.filesDir,"dot-qa-config.json");val key=File(context.filesDir,"dot-qa-client.key")
        assumeTrue(fixture.isFile&&key.isFile)
        val config=JSONObject(fixture.readText()).put("key_path",key.path)
        assertEquals("127.0.0.1",config.getString("host"))
        val state=JSONObject(NativeBridge.keyState(key.path));assertTrue(state.getBoolean("encrypted"))
        NativeBridge.keyForget(state.getString("fingerprint"))
        val phrase="dot-fixture-only".toCharArray()
        try {
            val unlocked=JSONObject(NativeBridge.keyUnlock(key.path,phrase));assertFalse(unlocked.has("error"))
            val good=JSONObject(NativeBridge.checkServer(config.toString()))
            assertTrue(good.optString("error"),good.optBoolean("ok"));assertTrue(good.getString("summary").contains("DNS over TLS: OK"))
            config.getJSONObject("dns").getJSONObject("tls").put("server_name","wrong.example")
            val bad=JSONObject(NativeBridge.checkServer(config.toString()))
            assertFalse("Wrong TLS name silently fell back",bad.optBoolean("ok"))
            config.getJSONObject("dns").getJSONObject("tls").put("server_name","one.one.one.one")
            val recovered=JSONObject(NativeBridge.checkServer(config.toString()))
            assertTrue(recovered.optString("error"),recovered.optBoolean("ok"))
            File(context.filesDir,"dot-qa-result.json").writeText(JSONObject().put("correct_tls",true).put("wrong_name_rejected",true).put("recovered",true)
                .put("original_key_encrypted",JSONObject(NativeBridge.keyState(key.path)).getBoolean("encrypted")).toString())
        } finally {phrase.fill('\u0000');NativeBridge.keyForget(state.getString("fingerprint"))}
    }
}
