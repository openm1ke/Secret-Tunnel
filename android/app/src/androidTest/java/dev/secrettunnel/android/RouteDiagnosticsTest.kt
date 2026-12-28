package dev.secrettunnel.android

import android.content.Intent
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class RouteDiagnosticsTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext

    @Test fun distinguishUnavailableFromFailureAndSeparateProbeErrors() {
        val ok = JSONObject("""{"status":"passed","ms":17}""")
        val full = JSONObject("""{"tcp":true,"udp":true}""")
        val partial = JSONObject("""{"tcp":true,"udp":false}""")
        assertEquals(tr("{0} мс", 17), ipv6CheckLabel(ok, full))
        assertTrue(ipv6CheckLabel(ok, partial).contains(tr("IPv6 выбранных приложений заблокирован внутри VPN.")))
        assertEquals("timeout", ipv6CheckLabel(JSONObject("""{"status":"failed","detail":"timeout"}"""), full))
        assertEquals(tr("Недоступен на этом маршруте"), ipv6CheckLabel(JSONObject("""{"status":"unsupported"}"""), null))
        assertEquals(tr("Нет проверки"), ipv6CheckLabel(null, null))
        val probe = tr("Ошибки проверок UDP: {0}. В потери трафика приложений не входят.", 2)
        assertTrue(TransportDiagnostics.describe(JSONObject("""{"udp_probe_errors":2}""")).contains(probe))
        assertFalse(TransportDiagnostics.describe(JSONObject()).contains(probe))
    }

    // Only the disposable lab supplies this file and synthetic SSH identity.
    @Test fun restrictedRelayKeepsRevocationAvailable() {
        assumeTrue(context.packageName.endsWith(".protectionlab"))
        assumeTrue(InstrumentationRegistry.getArguments().getString("routeLab") == "true")
        val dir = context.cacheDir
        val fixture = File(dir, "route-lab.json")
        val key = File(dir, "route-lab-key")
        val config = JSONObject(fixture.readText())
        val hop = config.getJSONArray("ssh_jumps").getJSONObject(0)
        config.put("key_path", key.path)
        hop.put("key_path", key.path)
        val registry = JSONObject(NativeBridge.deviceAccess(config.toString(), """{"op":"list"}"""))
        assertTrue(registry.getBoolean("owner"))
        val block = registry.getJSONObject("invitation_block")
        assertEquals(1, block.getInt("hop"))
        assertEquals("management", block.getString("reason"))
        assertTrue(JSONObject(NativeBridge.deviceAccess(config.toString(),
            """{"op":"invite","access":{"name":"Lab","tunnel":true,"files":false}}""")).has("error"))
        registry.getJSONArray("devices").put(JSONObject(
            """{"id":"0123456789abcdef0123456789abcdef","expires":null,"access":{"name":"Lab","files":false,"tunnel":true}}"""))
        registry.optJSONObject("dashboard")?.getJSONObject("states")?.put("0123456789abcdef0123456789abcdef",
            JSONObject("""{"manageable":true,"affected":0,"online":false}"""))
        val activity = instrumentation.startActivitySync(Intent(context, DeviceAccessActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
        try {
            instrumentation.runOnMainSync {
                val type = ProfileTransferActivity::class.java
                val session = type.getDeclaredField("session").apply { isAccessible = true }
                    .get(activity) as ProfileTransferSession
                session.devices!!.apply { serverId = "fixture"; this.registry = registry; expanded = "0123456789abcdef0123456789abcdef" }
                type.getDeclaredMethod("render").apply { isAccessible = true }.invoke(activity)
                fun labels(v: View): List<String> = when (v) {
                    is TextView -> listOf(v.text.toString())
                    is ViewGroup -> (0 until v.childCount).flatMap { labels(v.getChildAt(it)) }
                    else -> emptyList()
                }
                val shown = labels(activity.window.decorView)
                assertTrue(invitationRestriction(block) in shown)
                assertTrue(tr("Отозвать доступ") in shown)
                assertTrue(tr("Обновить список") in shown)
                assertFalse(tr("Добавить устройство") in shown)
            }
        } finally {
            instrumentation.runOnMainSync { activity.finish() }
        }
    }
}
