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
            if (BuildConfig.FLAVOR == "tv") {
                click(tr("Подключить с телефона"))
                lateinit var image:android.graphics.Bitmap
                await("Missing TV QR") {
                    val view = controls().filterIsInstance<android.widget.ImageView>()
                        .find { it.contentDescription == tr("Ожидаем телефон…") }
                    val bitmap = (view?.drawable as? android.graphics.drawable.BitmapDrawable)?.bitmap
                    if (bitmap != null) image=bitmap
                    bitmap != null
                }
                val pixels=IntArray(image.width*image.height)
                image.getPixels(pixels,0,image.width,0,0,image.width,image.height)
                val source=com.google.zxing.RGBLuminanceSource(image.width,image.height,pixels)
                val qr=com.google.zxing.BinaryBitmap(com.google.zxing.common.HybridBinarizer(source))
                val text=com.google.zxing.qrcode.QRCodeReader().decode(qr).text
                val wrong=text.substringBeforeLast('|')+"|"+"A".repeat(43)
                assertTrue(runCatching { TvPairing.scan(wrong).send(link,code) }.isFailure)
                TvPairing.scan(text).send(link,code)
                assertTrue(runCatching { TvPairing.scan(text).send(link,code) }.isFailure)
            } else {
                test.runOnMainSync {
                    val fields = controls().filterIsInstance<EditText>()
                    fields[0].setText(link)
                    fields[1].setText(code)
                }
                click(tr("Расшифровать и проверить"))
            }
            await("Missing verified preview") {
                val labels=controls().filterIsInstance<TextView>().map { it.text.toString() }
                tr("Файлы") in labels && labels.any { it.startsWith("SHA256:") } && tr("Туннель") !in labels
            }
            assertTrue(store.servers().none { it.host.isNotBlank() })
            click(tr("Принять приглашение"))
            await("Failed to save device") { controls().filterIsInstance<Button>().any { it.text.toString()==tr("Готово") } }
            val profiles=store.servers().filter { it.host=="127.0.0.1" }
            val chained=input.optBoolean("chained")
            assertEquals(if(chained) 2 else 1,profiles.size)
            val guest = profiles.single { (it.jumpServerId!=null)==chained }
            assertEquals(before.map { it.id },store.proxies().map { it.id })
            val access = DeviceAccessSession().apply { serverId=guest.id }
            val list = access.request(context,"list")
            assertEquals(!chained,list.getBoolean("owner"))
            if (!chained) {
                val dashboard=list.getJSONObject("dashboard")
                assertEquals("master",dashboard.getString("role"))
                val create=DeviceAccessSession().apply {
                    serverId=guest.id
                    registry=list
                    name="Family"
                    role="manager"
                }
                val pending=create.request(context,"invite").getJSONObject("device")
                assertEquals(dashboard.getString("me"),pending.getJSONObject("policy").getString("issuer"))
                create.confirmation=pending
                create.request(context,"revoke")
                create.role="master"
                assertTrue(runCatching { create.request(context,"invite") }.isFailure)
            }
            assertTrue(list.getJSONArray("devices").getJSONObject(0).getJSONObject("access").getBoolean("files"))
            assertTrue(JSONObject(NativeBridge.transferUnlock(link,code,false)).has("error"))
        } finally {
            test.runOnMainSync { activity.finish() }
            for (guest in store.servers().filter { it.host=="127.0.0.1" }.sortedBy { it.jumpServerId==null }) {
                store.proxies().filter { it.serverId==guest.id }.forEach { store.deleteProxy(it.id) }
                store.deleteServer(guest.id)
            }
        }
    }
}
