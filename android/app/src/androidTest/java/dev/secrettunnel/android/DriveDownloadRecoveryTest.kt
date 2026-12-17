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

class DriveDownloadRecoveryTest {
    private var events:DriveEvents?=null
    private val snapshots=java.util.concurrent.CopyOnWriteArrayList<DriveSnapshot>()
    @org.junit.After fun closeEvents(){events?.close()}
    private val context get()=InstrumentationRegistry.getInstrumentation().targetContext
    private fun fixture():JSONObject {
        val file=File(context.filesDir,"drive-qa/server.json")
        assumeTrue("Disposable download fixture not provided",file.isFile)
        return JSONObject(file.readText()).also{assertEquals("127.0.0.1",it.getString("host"));assertTrue(it.getString("user").startsWith("stdriveqa"))}
    }
    private fun call(config:JSONObject,root:File,q:JSONObject):JSONObject {
        val value=DriveApi.execute(config.toString(),root.path,DriveCommand.decode(q)).legacy()
        assertFalse(value.optString("error"),value.has("error"));return value
    }
    private fun setup(config:JSONObject):DriveSession {
        val store=SettingsStore(context);val id="download-recovery-qa"
        SettingsStore(context,id).apply{importKey(File(config.getString("key_path")).readBytes());fingerprint=config.getString("host_key_sha256")}
        store.saveServer(ServerProfile(id,"QA Downloads",config.getString("host"),config.getInt("port"),config.getString("user")))
        store.saveProxy(ProxyProfile(id,"QA Downloads",id,1080));store.activeProxyId=id
        return DriveSession.get(context).also{it.server=id;events=DriveEvents(it.root.path){value->snapshots.add(value)}}
    }
    private fun prepare(config:JSONObject,session:DriveSession):JSONObject {
        val page=call(config,session.root,JSONObject().put("op","page"))
        if(page.optBoolean("needs_key"))call(config,session.root,JSONObject().put("op","bind"))
        val input=File(context.filesDir,"download-source.bin")
        input.outputStream().use{out->repeat(192){out.write(ByteArray(65536){(it%251).toByte()})}}
        val extra=File(context.filesDir,"download-extra.bin").apply{writeText("extra")}
        call(config,session.root,JSONObject().put("op","enqueue").put("sources",JSONArray(listOf(input.path,extra.path))).put("folder",JSONObject.NULL))
        call(config,session.root,JSONObject().put("op","run_queue"))
        val files=call(config,session.root,JSONObject().put("op","page")).getJSONArray("files")
        val f=(0 until files.length()).map{files.getJSONObject(it)}.last{it.optString("name")==input.name}
        val small=(0 until files.length()).map{files.getJSONObject(it)}.last{it.optString("name")==extra.name}
        val entries=JSONArray(listOf(f,small).map{entry->JSONObject().put("id",entry.getString("id")).put("expected",entry.getJSONObject("expected")).put("name",entry.getString("name"))})
        val request=JSONObject().put("op","enqueue_downloads").put("files",entries)
        input.delete();extra.delete();return request
    }
    private fun verify(config:JSONObject,session:DriveSession) {
        val rows=call(config,session.root,JSONObject().put("op","page")).getJSONObject("downloads").getJSONArray("entries")
        assertEquals(2,rows.length());assertTrue(rows.getJSONObject(0).getBoolean("done"));assertTrue(rows.getJSONObject(1).getBoolean("done"))
        assertEquals("extra",File(rows.getJSONObject(1).getString("destination")).readText())
        val output=File(rows.getJSONObject(0).getString("destination"))
        val hash=java.security.MessageDigest.getInstance("SHA-256");repeat(192){hash.update(ByteArray(65536){(it%251).toByte()})}
        assertArrayEquals(hash.digest(),java.security.MessageDigest.getInstance("SHA-256").digest(output.readBytes()))
    }
    @Test fun downloadSurvivesDisconnectAndClosedScreen() {
        val config=fixture();val session=setup(config);session.journal.clear()
        call(config,session.root,JSONObject().put("op","discard_downloads"))
        val request=prepare(config,session)
        ActivityScenario.launch<DriveActivity>(Intent(context,DriveActivity::class.java)).use{activity->
            val deadline=android.os.SystemClock.elapsedRealtime()+180_000
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(100)
            activity.onActivity{session.run("QA download",DriveCommand.decode(request))}
            var dropped=false
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline){
                val progress=snapshots.lastOrNull()?.takeIf{it.state==DriveQueueState.RUNNING&&it.server==session.server}?.progress
                if(!dropped&&(progress?.done?:0)>65536){
                    java.net.Socket("127.0.0.1",32023).use{it.getOutputStream().write("drop\n".toByteArray());it.getInputStream().read()}
                    dropped=true;activity.onActivity{it.finish()}
                };Thread.sleep(100)
            }
            assertTrue("No mid-download interruption: ${session.message}",dropped);assertFalse(session.message,session.busy);assertNull(session.message,session.journal.read())
        };verify(config,session)
    }
    @Test fun systemSuspensionKeepsAutomaticRecovery() {
        val config=fixture();val session=setup(config);session.journal.clear()
        call(config,session.root,JSONObject().put("op","discard_downloads"))
        val request=prepare(config,session)
        ActivityScenario.launch<DriveActivity>(Intent(context,DriveActivity::class.java)).use{activity->
            val deadline=android.os.SystemClock.elapsedRealtime()+180_000
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(100)
            activity.onActivity{session.run("QA system suspend",DriveCommand.decode(request))}
            var suspended=false
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline){
                if(!suspended&&(snapshots.lastOrNull()?.takeIf{it.state==DriveQueueState.RUNNING&&it.server==session.server}?.progress?.done?:0)>65536){activity.onActivity{session.suspendForSystem()};suspended=true}
                Thread.sleep(100)
            }
            assertTrue(suspended);assertFalse(session.busy)
            assertTrue("System suspension disabled automatic recovery",session.journal.read()!!.enabled)
            activity.onActivity{session.restore()}
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(100)
            assertFalse(session.message,session.busy);assertNull(session.message,session.journal.read())
        };verify(config,session)
    }
    @Test fun stagePersistentDownload() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("download-restart-phase")=="stage")
        val config=fixture();val session=setup(config);session.journal.clear()
        call(config,session.root,JSONObject().put("op","discard_downloads"))
        session.journal.begin(session.server,DriveCommand.decode(prepare(config,session)))
    }
    @Test fun verifyPersistentDownload() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("download-restart-phase")=="verify")
        val config=fixture();val session=setup(config)
        assertNull(session.journal.read());verify(config,session)
    }
    @Test fun pauseIsDurableAndManualResumeKeepsBytes() {
        val config=fixture();val session=setup(config);session.journal.clear()
        call(config,session.root,JSONObject().put("op","discard_downloads"))
        val request=prepare(config,session)
        ActivityScenario.launch<DriveActivity>(Intent(context,DriveActivity::class.java)).use{activity->
            val deadline=android.os.SystemClock.elapsedRealtime()+180_000
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(100)
            activity.onActivity{session.run("QA pause",DriveCommand.decode(request))}
            var paused=false
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline){
                if(!paused&&(snapshots.lastOrNull()?.takeIf{it.state==DriveQueueState.RUNNING&&it.server==session.server}?.progress?.done?:0)>65536){activity.onActivity{session.pause()};paused=true}
                Thread.sleep(100)
            }
            assertTrue("No partial receive before pause; busy=${session.busy}; message=${session.message}; states=${snapshots.map{it.state}.distinct()}; done=${snapshots.maxOfOrNull{it.progress.done}}",paused);assertFalse(session.busy)
            assertFalse(session.journal.read()!!.enabled)
            activity.onActivity{session.restore()};Thread.sleep(1000);assertFalse("Paused queue auto-started",session.busy)
            activity.onActivity{session.resumeSaved()}
            while(session.busy&&android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(100)
            assertFalse(session.message,session.busy);assertNull(session.message,session.journal.read())
        };verify(config,session)
    }
}
