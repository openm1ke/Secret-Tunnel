package dev.secrettunnel.android

import android.content.Intent
import android.graphics.Bitmap
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.core.app.ActivityScenario
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import org.json.JSONObject
import org.json.JSONArray
import org.junit.Test
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class DriveTest {
    @Test fun desktopDriveThroughJniAndNativeScreen(){
        val inst=InstrumentationRegistry.getInstrumentation()
        val context=inst.targetContext
        val fixture=File(context.filesDir,"drive-qa")
        assumeTrue("Disposable loopback SSH fixture not provided",File(fixture,"server.json").isFile)
        val config=JSONObject(File(fixture,"server.json").readText())
        assertEquals("127.0.0.1",config.getString("host"))
        assertTrue(config.getString("user").startsWith("stdriveqa"))
        val run=File(fixture,"run-"+java.util.UUID.randomUUID()).apply{mkdirs()}
        val root=File(run,"jni")
        fun call(request:JSONObject):JSONObject {
            val value=JSONObject(NativeBridge.drive(config.toString(),request.toString(),root.path))
            assertFalse(value.optString("error"),value.has("error"));return value
        }
        fun op(name:String)=JSONObject().put("op",name)
        val page=call(op("page"))
        assertFalse(page.getBoolean("needs_key"))
        val files=page.getJSONArray("files")
        val original=(0 until files.length()).map{files.getJSONObject(it)}.first{it.optString("name")=="Пример.bin"}
        val destination=File(run,"downloaded.bin")
        call(op("save").put("id",original.getString("id")).put("expected",original.getJSONObject("expected")).put("destination",destination.path))
        val expected=ByteArray(1_048_579){(it%251).toByte()}
        assertArrayEquals(expected,destination.readBytes())
        val batchDir=File(run,"Android batch").apply{mkdirs()}
        File(batchDir,"empty").mkdir()
        File(batchDir,"first.txt").writeText("android-first")
        File(batchDir,"second.bin").writeBytes(expected)
        val enqueued=call(op("enqueue").put("sources",JSONArray(listOf(batchDir.path))).put("folder",JSONObject.NULL))
        assertEquals(4,enqueued.getInt("count"))
        call(op("run_queue"))
        val after=call(op("page"))
        assertTrue(after.isNull("queue"))
        assertEquals(files.length()+2,after.getJSONArray("files").length())
        val node=after.getJSONArray("files").let{a->(0 until a.length()).map{a.getJSONObject(it)}.first{it.optString("name")=="second.bin"}}
        val copied=File(run,"batch-download.bin")
        call(op("save").put("id",node.getString("id")).put("expected",node.getJSONObject("expected")).put("destination",copied.path))
        assertArrayEquals(expected,copied.readBytes())
        assertFalse(JSONObject(NativeBridge.driveProgress(false)).getBoolean("busy"))

        // Route through SettingsStore as the real screen does, using a distinct QA profile.
        val store=SettingsStore(context)
        val id="drive-qa"
        val scoped=SettingsStore(context,id)
        scoped.importKey(File(config.getString("key_path")).readBytes())
        store.saveServer(ServerProfile(id,"QA Drive",config.getString("host"),config.getInt("port"),config.getString("user")))
        scoped.fingerprint=config.getString("host_key_sha256")
        store.saveProxy(ProxyProfile(id,"QA Drive",id,1080));store.activeProxyId=id
        ActivityScenario.launch<DriveActivity>(Intent(context,DriveActivity::class.java)).use { scenario ->
            val deadline=android.os.SystemClock.elapsedRealtime()+25_000
            var opened=false
            fun contains(view:View):Boolean{
                if(view is TextView&&view.text.toString().contains("Пример.bin"))return true
                return view is ViewGroup&&(0 until view.childCount).any{contains(view.getChildAt(it))}
            }
            while(android.os.SystemClock.elapsedRealtime()<deadline){
                scenario.onActivity { activity -> opened=contains(activity.window.decorView) }
                if(opened)break
                Thread.sleep(200)
            }
            assertTrue("Real Drive screen did not show desktop file",opened)
            scenario.onActivity { activity ->
                val view=activity.window.decorView
                val image=Bitmap.createBitmap(view.width,view.height,Bitmap.Config.ARGB_8888)
                view.draw(android.graphics.Canvas(image))
                File(context.cacheDir,"drive-qa.png").outputStream().use{image.compress(Bitmap.CompressFormat.PNG,100,it)}
                image.recycle()
            }
        }
    }
}
