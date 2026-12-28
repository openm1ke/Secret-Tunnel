package dev.secrettunnel.android

import android.content.Intent
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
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
class DeviceAccessTest {
    private val test = InstrumentationRegistry.getInstrumentation()
    private val context = test.targetContext
    private fun views(v: View): List<View> = listOf(v) + if (v is ViewGroup)
        (0 until v.childCount).flatMap { views(v.getChildAt(it)) } else emptyList()

    private fun await(label: String, condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 20000
        while (SystemClock.elapsedRealtime() < deadline) {
            var ready = false
            test.runOnMainSync { ready = condition() }
            if (ready) return
            SystemClock.sleep(80)
        }
        fail(label)
    }

    @Test fun redeemFilesOnly() {
        assumeTrue(context.packageName.endsWith(".testbuild") && android.os.Build.MODEL.contains("sdk",true))
        assumeTrue(InstrumentationRegistry.getArguments().getString("fixture") == "true")
        val store = SettingsStore(context)
        check(!TunnelVpnService.active && store.servers().none { it.host.isNotBlank() })
        val file = File(context.cacheDir,"p2-local-fixture")
        val input = JSONObject(file.readText())
        check(file.delete())
        val link = input.getString("link")
        val code = input.getString("code")
        val before = store.proxies()
        val activity = test.startActivitySync(Intent(context,DeviceAccessActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)) as DeviceAccessActivity
        fun controls() = views(activity.window.decorView)
        fun click(title: String) = await("Button missing: $title") {
            controls().filterIsInstance<Button>().firstOrNull { it.isEnabled && it.text.toString()==title }?.performClick() == true
        }
        try {
            assertTrue(activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
            click(tr("Принять приглашение"))
            test.runOnMainSync {
                val fields = controls().filterIsInstance<EditText>()
                fields[0].setText(link)
                fields[1].setText(code)
            }
            click(tr("Расшифровать и проверить"))
            await("Missing verified preview") {
                val labels=controls().filterIsInstance<TextView>().map { it.text.toString() }
                tr("Файлы") in labels && labels.any { it.startsWith("SHA256:") } && tr("Туннель") !in labels
            }
            assertTrue(store.servers().none { it.host.isNotBlank() })
            click(tr("Принять приглашение"))
            await("Failed to save device") { controls().filterIsInstance<Button>().any { it.text.toString()==tr("Готово") } }
            val guest = store.servers().single { it.host=="127.0.0.1" }
            assertEquals(before.map { it.id },store.proxies().map { it.id })
            val access = DeviceAccessSession().apply { serverId=guest.id }
            val list = access.request(context,"list")
            assertFalse(list.getBoolean("owner"))
            assertTrue(list.getJSONArray("devices").getJSONObject(0).getJSONObject("access").getBoolean("files"))
            assertTrue(JSONObject(NativeBridge.transferUnlock(link,code,false)).has("error"))
        } finally {
            test.runOnMainSync { activity.finish() }
            for (guest in store.servers().filter { it.host=="127.0.0.1" }) {
                store.proxies().filter { it.serverId==guest.id }.forEach { store.deleteProxy(it.id) }
                store.deleteServer(guest.id)
            }
        }
    }
}
