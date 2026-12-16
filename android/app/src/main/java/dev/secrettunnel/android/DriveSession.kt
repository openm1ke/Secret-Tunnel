package dev.secrettunnel.android

import android.app.AlertDialog
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.text.InputType
import android.view.View
import android.widget.*
import androidx.core.view.WindowCompat
import org.json.JSONObject
import java.io.File
import java.text.DateFormat
import java.util.Date

/** A retained worker owns only the application context and sandbox files. */
internal class DriveSession(context: Context) {
    private val context = context.applicationContext
    val store = SettingsStore(this.context)
    val root = File(context.noBackupFilesDir, "drive-v1").apply { mkdirs() }
    var server = store.activeProxy?.serverId ?: store.servers().firstOrNull()?.id.orEmpty()
    var page: JSONObject? = null
    var folder: String? = null
    var trash = false
    var query = ""
    @Volatile var busy = false
    @Volatile var transferring = false
    var message = ""
    var changed: (() -> Unit)? = null
    val cancelled=java.util.concurrent.atomic.AtomicBoolean(false)
    var abandoned=false
    var readyExport: Pair<File,String>? = null
    var waitingExport: Pair<File,String>? = null
    var pickerUpload = true
    var versionTarget: String? = null
    var backupPhrase = ""
    private val main = Handler(Looper.getMainLooper())
    fun inputDirectory(id:String=server)=File(root,"imports/"+java.security.MessageDigest.getInstance("SHA-256").digest(id.toByteArray()).joinToString(""){ "%02x".format(it) })
    private fun notifyChange() { main.post { changed?.invoke() } }
    val journal = DriveQueueJournal(File(root, "queue-recovery.json"))
    fun pause() {
        journal.pause(); cancelled.set(true)
        if (busy) NativeBridge.driveProgress(true)
    }
    fun resumeSaved() {
        val job=journal.read() ?: return
        server=job.getString("server");run(tr("Восстанавливаем очередь…"),job.getJSONObject("request"))
    }
    fun restore() {
        val job=runCatching{journal.read()}.getOrNull() ?: return
        if (!busy && job.optBoolean("enabled")) {
            server=job.getString("server")
            run(tr("Восстанавливаем очередь…"),job.getJSONObject("request"))
        }
    }
    fun run(label: String, request: JSONObject, input: (() -> Unit)? = null, export: Pair<File,String>? = null) {
        if (busy || server.isEmpty()) return
        val id = server
        val transfer=request.optString("op") in setOf("enqueue","run_queue","enqueue_downloads","run_downloads")
        cancelled.set(false); busy = true; transferring=transfer; message = label; notifyChange()
        if (transfer) {
            try { DriveTransferService.start(context) } catch (e:Exception) {
                busy=false;transferring=false;message=e.message.orEmpty();notifyChange();return
            }
        }
        Thread {
            try {
                input?.invoke()
                check(!cancelled.get()) { tr("Передача остановлена") }
                NativeBridge.requireAvailable()
                val value = if (transfer) {
                    // Stage inputs before recording intent. No URI permissions are needed on restart.
                    journal.begin(id,request)
                    var attempt=0
                    var result:JSONObject
                    while (true) {
                        check(!cancelled.get()) { tr("Передача остановлена") }
                        try {
                            result=store.withSshConfig(store.route(id)) { config ->
                                fun call(q:JSONObject):JSONObject {
                                    check(!cancelled.get()){tr("Передача остановлена")}
                                    val v=JSONObject(NativeBridge.drive(config.toString(),q.toString(),root.path))
                                    check(!v.has("error")){v.optString("error")};return v
                                }
                                val state=journal.read() ?: error(tr("Передача остановлена"))
                                val download=state.getJSONObject("request").getString("op").contains("downloads")
                                if(download) {
                                    if(state.getJSONObject("request").getString("op")=="enqueue_downloads") {
                                        call(state.getJSONObject("request"));check(!cancelled.get()){tr("Передача остановлена")};journal.running(id,true)
                                    }
                                    call(JSONObject().put("op","run_downloads"))
                                } else {
                                if(state.getJSONObject("request").optString("op")=="enqueue") {
                                    val local=call(JSONObject().put("op","local_queue"))
                                    if(!local.optBoolean("queued")) call(state.getJSONObject("request"))
                                    check(!cancelled.get()){tr("Передача остановлена")}
                                    journal.running(id)
                                }
                                val local=call(JSONObject().put("op","local_queue"))
                                if(local.optBoolean("queued"))call(JSONObject().put("op","run_queue")) else JSONObject()
                                }
                            }
                            journal.clear();break
                        } catch(e:Exception) {
                            if(cancelled.get() || ++attempt>=4)throw e
                            message=tr("Связь прервана. Повтор {0} из {1}",attempt,3);notifyChange()
                            val network=context.getSystemService(android.net.ConnectivityManager::class.java)
                            while(!cancelled.get() && network.activeNetwork==null) {
                                message=tr("Ожидаем сеть. Очередь сохранена.");notifyChange();Thread.sleep(1000)
                            }
                            val deadline=android.os.SystemClock.elapsedRealtime()+(2000L shl (attempt-1))
                            while(!cancelled.get()&&android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(200)
                        }
                    }
                    result
                } else store.withSshConfig(store.route(id)) {
                    JSONObject(NativeBridge.drive(it.toString(), request.toString(), root.path))
                }
                check(!value.has("error")) { value.optString("error") }
                if(request.optString("op")=="discard" || (request.optString("op")=="discard_downloads" && journal.read()?.getJSONObject("request")?.optString("op")?.contains("downloads")==true))journal.clear()
                if (request.optString("op") == "page") { page = value; message = "" }
                else if (export != null) { readyExport = export; message = tr("Файл готов к сохранению.") }
                else {
                    val refreshed = store.withSshConfig(store.route(id)) {
                        JSONObject(NativeBridge.drive(it.toString(), JSONObject().put("op","page").toString(), root.path))
                    }
                    check(!refreshed.has("error")) { refreshed.optString("error") }
                    page = refreshed; message = tr("Готово")
                }
            } catch (error: Exception) {
                if (request.optString("op") == "page") page = null
                if(transfer)runCatching{journal.pause()}
                message = ConnectionMessages.describe(error.message ?: tr("Не удалось выполнить файловую операцию."))
                export?.first?.delete()
                if(request.optString("op") in setOf("enqueue","run_queue","discard","enqueue_downloads","run_downloads"))runCatching{
                    page=store.withSshConfig(store.route(id)){JSONObject(NativeBridge.drive(it.toString(),JSONObject().put("op","page").toString(),root.path))}
                }
            } finally {
                val last=page
                if(last!=null&&last.isNull("queue")&&journal.read()==null)inputDirectory(id).deleteRecursively()
                transferring=false; busy = false; if(abandoned){readyExport?.first?.delete();readyExport=null}; notifyChange() }
        }.start()
    }
    companion object {
        @Volatile private var instance:DriveSession?=null
        fun get(context:Context):DriveSession = instance ?: synchronized(this) {
            instance ?: DriveSession(context.applicationContext).also{instance=it}
        }
    }
    fun refresh() = run(tr("Читаем каталог…"), JSONObject().put("op","page"))
}
