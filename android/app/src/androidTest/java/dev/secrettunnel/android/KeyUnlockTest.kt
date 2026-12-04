package dev.secrettunnel.android

import android.app.AlertDialog
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Rect
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.TextView
import android.view.inputmethod.InputMethodManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.json.JSONObject
import java.io.File
import java.net.ServerSocket
import java.net.InetAddress
import java.util.UUID
import java.util.concurrent.atomic.AtomicReference

/** Host generates a disposable encrypted key; no private key is in the repo. */
@RunWith(AndroidJUnit4::class)
class KeyUnlockTest {
    private val instrumentation=InstrumentationRegistry.getInstrumentation()
    private val target get()=instrumentation.targetContext
    private val phrase="  fixture 🔑 phrase  "
    private fun fixture():ByteArray {
        val name=InstrumentationRegistry.getArguments().getString("key_file")
        assumeTrue("Provide a generated encrypted fixture in the test app's files directory",name!=null)
        val file=File(target.filesDir,name!!)
        require(file.canonicalFile.parentFile==target.filesDir.canonicalFile)
        return file.readBytes()
    }
    private fun isolated():Pair<Context,String> {
        val name="key-unlock-test-"+UUID.randomUUID()
        return object:ContextWrapper(target) {
            override fun getSharedPreferences(ignored:String,mode:Int)=super.getSharedPreferences(name,mode)
        } to name
    }
    private fun views(view:View):Sequence<View> = sequence {
        yield(view)
        if(view is ViewGroup)for(index in 0 until view.childCount)yieldAll(views(view.getChildAt(index)))
    }
    private fun awaitMain(condition:()->Boolean) {
        val deadline=SystemClock.elapsedRealtime()+15000
        while(true) {
            var ready=false;instrumentation.runOnMainSync { ready=condition() }
            if(ready)return
            if(SystemClock.elapsedRealtime()>=deadline)fail("Key unlock UI did not reach its expected state")
            SystemClock.sleep(20)
        }
    }
    private fun sshCheck(store:SettingsStore,port:Int):String=store.withKeyFile {
        NativeBridge.checkServer(JSONObject().put("host","127.0.0.1").put("port",port)
            .put("user","fixture").put("key_path",it.absolutePath)
            .put("host_key_sha256","SHA256:"+"A".repeat(43)).put("check_agent",false).toString())
    }
    @Test fun jniUnlockKeepsKeystoreBytesAndClearsPhraseArrays() {
        val bytes=fixture();val(context,prefsName)=isolated();val store=SettingsStore(context)
        var fingerprint=""
        try {
            store.importKey(bytes)
            val initial=SshKeyAccess.state(store);fingerprint=initial.getString("fingerprint")
            SshKeyAccess.forget(fingerprint)
            assertTrue(initial.getBoolean("encrypted"));assertFalse(SshKeyAccess.state(store).getBoolean("unlocked"))
            val saved=context.getSharedPreferences("tunnel",Context.MODE_PRIVATE).all
            val wrong="wrong disposable phrase".toCharArray()
            assertTrue(runCatching { SshKeyAccess.unlock(store,wrong) }.isFailure)
            assertTrue(wrong.all { it=='\u0000' })
            val correct=phrase.toCharArray()
            assertTrue(SshKeyAccess.unlock(store,correct).getBoolean("unlocked"))
            assertTrue(correct.all { it=='\u0000' })
            assertTrue(SshKeyAccess.state(store).getBoolean("unlocked"))
            ServerSocket(0,1,InetAddress.getByName("127.0.0.1")).use { listener ->
                listener.soTimeout=5000
                val banner=AtomicReference("")
                val peer=Thread { runCatching { listener.accept().use { socket ->
                    socket.soTimeout=3000;banner.set(socket.getInputStream().bufferedReader().readLine().orEmpty())
                } } };peer.start()
                val response=sshCheck(store,listener.localPort)
                peer.join(6000)
                assertTrue("Unlocked identity did not reach SSH",banner.get().startsWith("SSH-2.0-"))
                assertFalse(response.contains("SSH_KEY_LOCKED"))
            }
            assertArrayEquals(bytes,store.decryptKey())
            assertEquals(saved,context.getSharedPreferences("tunnel",Context.MODE_PRIVATE).all)
            assertFalse(saved.values.any { it is String&&(it.contains("PRIVATE KEY")||it.contains(phrase)) })
            var temporary:File?=null
            runCatching { store.withKeyFile { temporary=it;throw IllegalStateException("fixture cleanup") } }
            assertFalse(temporary!!.exists())
            SshKeyAccess.forget(fingerprint)
            assertFalse(SshKeyAccess.state(store).getBoolean("unlocked"))
            assertTrue(sshCheck(store,1).contains("SSH_KEY_LOCKED"))
        } finally { if(fingerprint.isNotBlank())SshKeyAccess.forget(fingerprint);bytes.fill(0);target.deleteSharedPreferences(prefsName) }
    }
    @Test fun dialogHandlesWrongPhraseUnlockAndForgetWithoutSavingInput() {
        val bytes=fixture();val(context,prefsName)=isolated();val store=SettingsStore(context)
        store.importKey(bytes);bytes.fill(0)
        val fingerprint=SshKeyAccess.state(store).getString("fingerprint");SshKeyAccess.forget(fingerprint)
        val activity=instrumentation.startActivitySync(Intent(target,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        var dialog:AlertDialog?=null
        try {
            instrumentation.runOnMainSync { dialog=KeyUnlockDialog.show(activity,activity,store) }
            fun field()=views(dialog!!.window!!.decorView).filterIsInstance<EditText>().single()
            awaitMain { field().visibility==View.VISIBLE&&field().isEnabled }
            instrumentation.runOnMainSync {
                field().requestFocus()
                (activity.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showSoftInput(field(),InputMethodManager.SHOW_IMPLICIT)
            }
            instrumentation.waitForIdleSync();SystemClock.sleep(250)
            instrumentation.runOnMainSync {
                val visible=Rect();dialog!!.window!!.decorView.getWindowVisibleDisplayFrame(visible)
                val position=IntArray(2);val button=dialog!!.getButton(AlertDialog.BUTTON_POSITIVE);button.getLocationOnScreen(position)
                assertTrue("Unlock action is behind the keyboard",position[1]+button.height<=visible.bottom)
            }
            instrumentation.runOnMainSync {
                field().setText("wrong disposable phrase")
                dialog!!.getButton(AlertDialog.BUTTON_POSITIVE).performClick()
                assertEquals("",field().text.toString())
                assertFalse(field().isSaveEnabled)
            }
            awaitMain { views(dialog!!.window!!.decorView).filterIsInstance<TextView>().any { it.text.toString()==tr("Не удалось расшифровать ключ. Проверьте парольную фразу и файл ключа.") } }
            instrumentation.runOnMainSync {
                field().setText(phrase);dialog!!.getButton(AlertDialog.BUTTON_POSITIVE).performClick()
                assertEquals("",field().text.toString())
            }
            awaitMain { dialog!!.getButton(AlertDialog.BUTTON_POSITIVE).text.toString()==tr("Забыть") }
            instrumentation.waitForIdleSync();SystemClock.sleep(150)
            instrumentation.runOnMainSync {
                val button=dialog!!.getButton(AlertDialog.BUTTON_POSITIVE)
                val display=button.transformationMethod?.getTransformation(button.text,button)?:button.text
                assertTrue("Unlock action label is clipped",button.paint.measureText(display.toString())<=button.width-button.paddingLeft-button.paddingRight+1f)
            }
            val screenshot=instrumentation.uiAutomation.takeScreenshot()
            File(target.getExternalFilesDir(null),"key-unlock.png").outputStream().use { screenshot.compress(Bitmap.CompressFormat.PNG,100,it) };screenshot.recycle()
            instrumentation.runOnMainSync { dialog!!.getButton(AlertDialog.BUTTON_POSITIVE).performClick() }
            awaitMain { field().visibility==View.VISIBLE&&field().isEnabled }
            assertFalse(SshKeyAccess.state(store).getBoolean("unlocked"))
        } finally {
            instrumentation.runOnMainSync { dialog?.dismiss();activity.finish() }
            SshKeyAccess.forget(fingerprint);target.deleteSharedPreferences(prefsName)
        }
    }
}
