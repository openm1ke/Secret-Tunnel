package dev.secrettunnel.android

import android.content.Intent
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.json.JSONObject
import org.json.JSONArray
import java.io.File

class DriveRecoveryTest {
    private var events:DriveEvents?=null
    private val snapshots=java.util.concurrent.CopyOnWriteArrayList<DriveSnapshot>()
    @org.junit.After fun closeEvents(){events?.close()}
    private val context get()=InstrumentationRegistry.getInstrumentation().targetContext
    private fun fixture():JSONObject {
        val file=File(context.filesDir,"drive-qa/server.json")
        assumeTrue("Disposable recovery fixture not provided",file.isFile)
        return JSONObject(file.readText()).also {assertEquals("127.0.0.1",it.getString("host"));assertTrue(it.getString("user").startsWith("stdriveqa"))}
    }
    private fun call(config:JSONObject,root:File,q:JSONObject):JSONObject {
        val result=DriveApi.execute(config.toString(),root.path,DriveCommand.decode(q)).legacy()
        assertFalse(result.optString("error"),result.has("error"));return result
    }
    private fun setup(config:JSONObject):DriveSession {
        val store=SettingsStore(context);val id="drive-recovery-qa"
        SettingsStore(context,id).apply {importKey(File(config.getString("key_path")).readBytes());fingerprint=config.getString("host_key_sha256")}
        store.saveServer(ServerProfile(id,"QA Recovery",config.getString("host"),config.getInt("port"),config.getString("user")))
        store.saveProxy(ProxyProfile(id,"QA Recovery",id,1080));store.activeProxyId=id
        return DriveSession.get(context).also{it.server=id;events=DriveEvents(it.root.path){value->snapshots.add(value)}}
    }
    /** Stage a job only; the host kills/relaunches the ordinary app to exercise process recovery. */
    @Test fun stagePersistentJob() {
        assumeTrue("Host-orchestrated restart not requested",InstrumentationRegistry.getArguments().getString("drive-restart-phase")=="stage")
        val config=fixture();val session=setup(config)
        if(call(config,session.root,JSONObject().put("op","page")).optBoolean("needs_key"))call(config,session.root,JSONObject().put("op","bind"))
        session.journal.clear()
        val input=File(session.inputDirectory().apply{mkdirs()},"restart-${System.currentTimeMillis()}.bin")
        input.outputStream().use{out->repeat(256){out.write(ByteArray(65536){(it%251).toByte()})}}
        session.journal.begin(session.server,DriveCommand.decode(JSONObject().put("op","enqueue").put("sources",JSONArray(listOf(input.path))).put("folder",JSONObject.NULL)))
        File(context.filesDir,"drive-qa/restart-name").writeText(input.name)
        assertTrue(session.journal.read()!!.enabled)
    }
    @Test fun verifyPersistentJob() {
        assumeTrue("Host-orchestrated restart not requested",InstrumentationRegistry.getArguments().getString("drive-restart-phase")=="verify")
        val config=fixture();val session=setup(config)
        val name=File(context.filesDir,"drive-qa/restart-name").readText()
        assertNull("Intent still pending",session.journal.read())
        val page=call(config,session.root,JSONObject().put("op","page"))
        val files=page.getJSONArray("files")
        val matching=(0 until files.length()).map{files.getJSONObject(it)}.filter{it.optString("name")==name}
        assertEquals(1,matching.size)
        val output=File(context.cacheDir,"restart-download-${System.nanoTime()}")
        call(config,session.root,JSONObject().put("op","save").put("id",matching[0].getString("id")).put("expected",matching[0].getJSONObject("expected")).put("destination",output.path))
        val hash=java.security.MessageDigest.getInstance("SHA-256")
        repeat(256){hash.update(ByteArray(65536){(it%251).toByte()})}
        assertArrayEquals(hash.digest(),java.security.MessageDigest.getInstance("SHA-256").digest(output.readBytes()));output.delete()
    }
    @Test fun serviceOutlivesScreenAndRecoversAfterSshDrop() {
        val config=fixture();val session=setup(config)
        if(call(config,session.root,JSONObject().put("op","page")).optBoolean("needs_key"))call(config,session.root,JSONObject().put("op","bind"))
        session.journal.clear()
        val input=File(session.inputDirectory().apply{mkdirs()},"network-${System.currentTimeMillis()}.bin")

        val request=JSONObject().put("op","enqueue").put("sources",JSONArray(listOf(input.path))).put("folder",JSONObject.NULL)
        var expected=ByteArray(0)
        ActivityScenario.launch<DriveActivity>(Intent(context,DriveActivity::class.java)).use { activity ->
            // Initial page load may still own the native worker.
            val deadline=android.os.SystemClock.elapsedRealtime()+180_000
            while(session.busy && android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(100)
            input.parentFile!!.mkdirs()
            input.outputStream().use{out->repeat(192){out.write(ByteArray(65536){(it%251).toByte()})}}
            expected=java.security.MessageDigest.getInstance("SHA-256").digest(input.readBytes())
            activity.onActivity{session.run("QA transfer",DriveCommand.decode(request))}
            var dropped=false
            while(session.busy && android.os.SystemClock.elapsedRealtime()<deadline) {
                val progress=snapshots.lastOrNull()?.takeIf{it.state==DriveQueueState.RUNNING&&it.server==session.server}?.progress
                if(!dropped && (progress?.done?:0)>65536) {
                    java.net.Socket("127.0.0.1",32023).use {it.getOutputStream().write("drop\n".toByteArray());it.getInputStream().read()}
                    dropped=true
                    activity.onActivity{it.finish()}
                }
                Thread.sleep(100)
            }
            assertTrue("No retry snapshot; busy=${session.busy}; message=${session.message}; states=${snapshots.map{it.state}.distinct()}; done=${snapshots.maxOfOrNull{it.progress.done}}",snapshots.any{it.state==DriveQueueState.RETRYING})
            assertTrue("No mid-upload fault injected: ${session.message}",dropped)
            assertFalse("Transfer did not finish",session.busy)
            assertNull("Recovery intent remains: ${session.message}",session.journal.read())
        }
        val page=call(config,session.root,JSONObject().put("op","page"))
        val files=page.getJSONArray("files")
        val matching=(0 until files.length()).map{files.getJSONObject(it)}.filter{it.optString("name")==input.name}
        assertEquals("Duplicate file after retry",1,matching.size)
        val output=File(context.cacheDir,"recovery-download-${System.nanoTime()}")
        call(config,session.root,JSONObject().put("op","save").put("id",matching[0].getString("id")).put("expected",matching[0].getJSONObject("expected")).put("destination",output.path))
        assertArrayEquals(expected,java.security.MessageDigest.getInstance("SHA-256").digest(output.readBytes()));output.delete()
    }
}
