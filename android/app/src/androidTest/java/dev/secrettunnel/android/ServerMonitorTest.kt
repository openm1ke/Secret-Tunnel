package dev.secrettunnel.android

import android.content.Intent
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.TextView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class ServerMonitorTest {
    @Test fun diagnosticsAndFailures(){
        val api=ServerApi(NativeBridge)
        assertEquals("SecretTunnel-1.2.3-server-linux-x86_64.tar.gz",api.download("1.2.3").asset)
        assertEquals(CoreEvidence.UNKNOWN,api.diagnostics().failClosed)
        assertFalse(api.cancel("a".repeat(32)))
        try { api.check("private");fail() }
        catch(e:ServerApi.Failure){assertEquals(CoreErrorCode.INVALID_ENDPOINT,e.code);assertFalse(e.message.orEmpty().contains("private"))}
    }
    @Test fun realSshSnapshotAndNativeScreen(){
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val fixture=File(context.filesDir,"monitor-qa/server.json")
        assumeTrue("Disposable loopback monitor fixture not supplied",fixture.isFile)
        val config=JSONObject(fixture.readText())
        assertEquals("127.0.0.1",config.getString("host"))
        assertTrue(config.getString("user").startsWith("stmonitorqa"))
        val api=ServerApi(NativeBridge)
        assertNull(api.check(config.toString()).installed)
        val result=api.inspect(config.toString(),"b".repeat(32),false).json()
        assertFalse(result.optString("error"),result.has("error"))
        assertEquals(1,result.getInt("schema"))
        assertTrue(result.getLong("memory_total")>0)
        assertTrue(result.isNull("agent_version"))
        assertEquals("active",result.getString("ssh"))
        assertEquals("not_requested",result.getJSONObject("updates").getString("status"))
        val updates=JSONObject(NativeBridge.serverMonitor(config.toString(),true))
        assertFalse(updates.optString("error"),updates.has("error"))
        assertFalse(updates.getJSONObject("updates").isNull("checked_at"))
        val wrong=JSONObject(config.toString()).put("host_key_sha256","SHA256:"+"A".repeat(43))
        assertTrue(JSONObject(NativeBridge.serverMonitor(wrong.toString(),false)).has("error"))
        val store=SettingsStore(context);val id="monitor-qa"
        val scoped=SettingsStore(context,id)
        scoped.importKey(File(config.getString("key_path")).readBytes())
        store.saveServer(ServerProfile(id,"Monitor QA",config.getString("host"),config.getInt("port"),config.getString("user")))
        scoped.fingerprint=config.getString("host_key_sha256")
        store.saveProxy(ProxyProfile(id,"Monitor QA",id,1080));store.activeProxyId=id
        ActivityScenario.launch<ServerMonitorActivity>(Intent(context,ServerMonitorActivity::class.java)).use{scenario->
            fun views(v:View):List<View> = listOf(v)+if(v is ViewGroup)(0 until v.childCount).flatMap{views(v.getChildAt(it))}else emptyList()
            scenario.onActivity{activity->views(activity.window.decorView).filterIsInstance<Button>().first{it.text.toString()=="Обновить состояние"}.performClick()}
            val deadline=android.os.SystemClock.elapsedRealtime()+30_000;var ready=false
            while(android.os.SystemClock.elapsedRealtime()<deadline){
                scenario.onActivity{activity->ready=views(activity.window.decorView).filterIsInstance<TextView>().any{it.text.toString()=="Снимок получен"}}
                if(ready)break
                Thread.sleep(200)
            }
            assertTrue("Native monitor did not show a real SSH snapshot",ready)
            scenario.onActivity{activity->
                val view=activity.window.decorView;val image=android.graphics.Bitmap.createBitmap(view.width,view.height,android.graphics.Bitmap.Config.ARGB_8888)
                view.draw(android.graphics.Canvas(image))
                File(context.cacheDir,"monitor-qa.png").outputStream().use{image.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}
                image.recycle()
            }
        }
    }
}

