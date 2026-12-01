package dev.secrettunnel.android

import android.content.Intent
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** UI-only fixture: no VPN consent, socket, SSH server or real credentials. */
@RunWith(AndroidJUnit4::class)
class TransportHealthUiTest {
    @Test fun inspectExpandableDiagnostics() {
        val instrument = InstrumentationRegistry.getInstrumentation()
        val context = instrument.targetContext
        assumeTrue(context.packageName.endsWith(".testbuild") &&
            InstrumentationRegistry.getArguments().getString("runHealthUi") == "true")
        val oldPhase = TunnelVpnService.phase
        assumeTrue(!TunnelVpnService.active && !TunnelVpnService.nativeStatusAvailable)
        val oldLanguage = AppLocalization.language
        val ready = File(context.filesDir, "health-ui-ready")
        val finish = File(context.filesDir, "health-ui-finish")
        ready.delete(); finish.delete()
        AppLocalization.select(context, AppLanguage.RUSSIAN)
        val activity = instrument.startActivitySync(Intent(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)) as MainActivity
        fun views(root: View): List<View> = listOf(root) + if(root is ViewGroup)
            (0 until root.childCount).flatMap { views(root.getChildAt(it)) } else emptyList()
        val sample = JSONObject("""{"heartbeat":"confirmed","ack_age_ms":120,"rtt_ms":23,"payload_age_ms":3000,"active_flows":8,"flow_limit":256,"rejected_total":0,"queues":{"send_bytes":16384,"send_budget":8388608,"receive_bytes":0,"receive_budget":268435456},"peer":{"fresh":false,"sample_age_ms":17000,"queues":{}}}""")
        try {
            instrument.runOnMainSync {
                TunnelVpnService.phase = "Работает"
                MainActivity::class.java.getDeclaredField("lastStatus").apply { isAccessible = true }
                    .set(activity, JSONObject().put("running", true).put("health", sample))
                MainActivity::class.java.getDeclaredMethod("refreshConnectionHealth").apply { isAccessible = true }.invoke(activity)
                val button = views(activity.window.decorView).filterIsInstance<Button>().first { it.text == "Диагностика туннеля" }
                assertEquals(View.VISIBLE, button.visibility)
                assertTrue(button.performClick())
                val detail = views(activity.window.decorView).filterIsInstance<TextView>().first { it.text.contains("Последние данные") }
                assertEquals(View.VISIBLE, detail.visibility)
                assertTrue(detail.text.contains("8 из 256"))
                assertTrue(detail.text.contains("Показатели агента устарели"))
            }
            ready.writeText("UI-only synthetic snapshot; no VPN session")
            val deadline = System.currentTimeMillis() + 60_000
            while(!finish.exists() && System.currentTimeMillis() < deadline) Thread.sleep(200)
        } finally {
            instrument.runOnMainSync { activity.finish() }
            TunnelVpnService.phase = oldPhase
            AppLocalization.select(context, oldLanguage)
            ready.delete(); finish.delete()
        }
    }
}
