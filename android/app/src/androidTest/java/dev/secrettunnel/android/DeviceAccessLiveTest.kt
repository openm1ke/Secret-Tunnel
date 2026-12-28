package dev.secrettunnel.android

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.graphics.BitmapFactory
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.google.zxing.BinaryBitmap
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Explicit opt-in on a clean QA install. The owner supplies short-lived PNGs
 * and separate codes in private cache. No camera, VPN or owner key is used.
 */
@RunWith(AndroidJUnit4::class)
class DeviceAccessLiveTest {
    private val test = InstrumentationRegistry.getInstrumentation()
    private val context = test.targetContext
    private val store by lazy { SettingsStore(context) }
    private val work by lazy { File(context.cacheDir, "device-lab") }
    private fun guard() {
        assumeTrue(context.packageName == "dev.secrettunnel.android.protectionlab")
        assumeTrue(InstrumentationRegistry.getArguments().getString("pairLab") == "true")
        check(!TunnelVpnService.active && work.isDirectory)
    }

    private fun views(v: View): List<View> = listOf(v) + if (v is ViewGroup)
        (0 until v.childCount).flatMap { views(v.getChildAt(it)) } else emptyList()

    private fun await(label: String, condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 55000
        while (SystemClock.elapsedRealtime() < deadline) {
            var ready = false
            test.runOnMainSync { ready = condition() }
            if (ready) return
            SystemClock.sleep(100)
        }
        fail(label)
    }

    private fun scan(name: String): String {
        val png = File(work, "$name.png")
        val image = requireNotNull(BitmapFactory.decodeFile(png.path))
        check(png.delete())
        val pixels = IntArray(image.width * image.height)
        image.getPixels(pixels, 0, image.width, 0, 0, image.width, image.height)
        val source = RGBLuminanceSource(image.width, image.height, pixels)
        image.recycle()
        return QRCodeReader().decode(BinaryBitmap(HybridBinarizer(source))).text
    }

    private fun join(name: String, tunnel: Boolean) {
        val link = scan(name)
        check(link.startsWith("secrettunnel://pair#stp1."))
        val secret = File(work, "$name.code")
        val code = secret.readText().trim()
        check(secret.delete())
        val preview = JSONObject(NativeBridge.transferUnlock(link,code,true))
        val profile = preview.getJSONArray("servers").getJSONObject(0)
        check(profile.getString("user").matches(Regex("stp2qa[a-f0-9]{8}")))
        check(profile.getString("name") == name && !profile.has("private_key"))
        val permissions = preview.getJSONObject("invitation")
        assertEquals(tunnel,permissions.getBoolean("tunnel"))
        assertEquals(!tunnel,permissions.getBoolean("files"))
        val before = store.proxies().size
        val activity = test.startActivitySync(Intent(context,DeviceAccessActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)) as DeviceAccessActivity
        fun controls() = views(activity.window.decorView)
        fun click(title: String) = await("Button missing: $title") {
            controls().filterIsInstance<Button>().firstOrNull { it.isEnabled && it.text.toString()==title }?.performClick() == true
        }
        try {
            assertTrue(activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
            click(tr("Принять приглашение"))
            // Feed the decoded result through the production scanner callback.
            val result = Intent().putExtra("SCAN_RESULT",link).putExtra("SCAN_RESULT_FORMAT","QR_CODE")
            val monitor = test.addMonitor("com.journeyapps.barcodescanner.CaptureActivity",
                Instrumentation.ActivityResult(Activity.RESULT_OK,result),true)
            try {
                click(tr("Сканировать QR-код"))
                await("Scanner result not applied") {
                    controls().filterIsInstance<EditText>().firstOrNull()?.text?.toString() == link
                }
                check(monitor.hits == 1)
            } finally { test.removeMonitor(monitor) }
            test.runOnMainSync { controls().filterIsInstance<EditText>().last().setText(code) }
            click(tr("Расшифровать и проверить"))
            await("Missing verified preview") {
                val labels=controls().filterIsInstance<TextView>().map { it.text.toString() }
                deviceRights(permissions) in labels && profile.getString("host_key_sha256") in labels
            }
            assertTrue(store.servers().none { it.name == name })
            click(tr("Принять приглашение"))
            await("Device not saved") { controls().filterIsInstance<Button>().any { it.text.toString()==tr("Готово") } }
            assertEquals(before + if(tunnel) 1 else 0,store.proxies().size)
        } finally {
            test.runOnMainSync { activity.finish() }
            test.waitForIdleSync()
        }
    }

    private fun checkGuest(name: String, tunnel: Boolean) {
        val profile = store.servers().single { it.name == name }
        val state = DeviceAccessSession().apply { serverId=profile.id }
        val list = state.request(context,"list")
        assertFalse(list.getBoolean("owner"))
        val rows = list.getJSONArray("devices")
        assertEquals(1,rows.length())
        val row = rows.getJSONObject(0)
        assertEquals(tunnel,row.getJSONObject("access").getBoolean("tunnel"))
        assertEquals(!tunnel,row.getJSONObject("access").getBoolean("files"))
        assertTrue(row.isNull("expires"))
        store.withSshConfig(store.route(profile.id)) { config ->
            val raw = config.toString()
            val info = JSONObject(NativeBridge.checkServer(raw))
            assertEquals("Unexpected STMUX access",tunnel,info.getBoolean("ok"))
            if (tunnel) check(info.getString("summary").contains("STMUX003"))
            val attempt=JSONObject().put("op","revoke").put("id",row.getString("id")).put("pending",false)
            assertTrue(JSONObject(NativeBridge.deviceAccess(raw,attempt.toString())).has("error"))
            val root=File(work,"files-$name").apply { mkdirs() }
            fun drive(request:JSONObject)=DriveApi.execute(raw,root.path,DriveCommand.decode(request)).legacy()
            fun op(tag:String)=JSONObject().put("op",tag)
            if(tunnel) {
                try { drive(op("page")); fail("Tunnel key opened storage") } catch (_: DriveFailure) {}
            } else {
                if (drive(op("page")).getBoolean("needs_key")) drive(op("bind"))
                assertFalse(drive(op("page")).getBoolean("needs_key"))
                val source=File(work,"probe.bin")
                val bytes=ByteArray(65537){(it%251).toByte()}
                source.writeBytes(bytes)
                drive(op("enqueue").put("sources",JSONArray(listOf(source.path))).put("folder",JSONObject.NULL))
                drive(op("run_queue"))
                val files=drive(op("page")).getJSONArray("files")
                val item=(0 until files.length()).map { files.getJSONObject(it) }.single { it.optString("name") == source.name }
                val dest=File(work,"readback.bin")
                drive(op("save").put("id",item.getString("id")).put("expected",item.getJSONObject("expected")).put("destination",dest.path))
                assertArrayEquals(bytes,dest.readBytes())
            }
        }
        assertFalse(state.request(context,"list").getBoolean("owner"))
    }

    @Test fun enroll() {
        guard()
        check(store.servers().none { it.host.isNotBlank() })
        join("P2Tunnel",true)
        join("P2Files",false)
    }

    @Test fun grants() {
        guard()
        checkGuest("P2Tunnel",true)
        checkGuest("P2Files",false)
    }

    @Test fun afterTunnelRevocation() {
        guard()
        val tunnel=store.servers().single { it.name=="P2Tunnel" }
        val files=store.servers().single { it.name=="P2Files" }
        val live = DeviceAccessSession().apply { serverId=files.id }
        assertFalse(live.request(context,"list").getBoolean("owner"))
        store.withSshConfig(store.route(tunnel.id)) { config ->
            assertTrue(JSONObject(NativeBridge.deviceAccess(config.toString(),"""{"op":"list"}""")).has("error"))
        }
        store.withSshConfig(store.route(files.id)) { config ->
            val root=File(work,"files-P2Files")
            val page=DriveApi.execute(config.toString(),root.path,DriveCommand.decode(JSONObject().put("op","page"))).legacy()
            val item=page.getJSONArray("files").getJSONObject(0)
            val dest=File(work,"after.bin")
            val command=JSONObject().put("op","save").put("id",item.getString("id")).put("expected",item.getJSONObject("expected")).put("destination",dest.path)
            DriveApi.execute(config.toString(),root.path,DriveCommand.decode(command))
            assertArrayEquals(File(work,"probe.bin").readBytes(),dest.readBytes())
        }
    }
}
