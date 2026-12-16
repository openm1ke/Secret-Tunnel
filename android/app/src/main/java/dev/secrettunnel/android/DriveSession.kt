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
    @Volatile private var suspended=false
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
        suspended=false;cancelled.set(true);journal.pause()
        if (busy) NativeBridge.driveProgress(true)
    }
    fun suspendForSystem() {
        suspended=true;cancelled.set(true);journal.suspend()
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
        suspended=false;cancelled.set(false); busy = true; transferring=transfer; message = label; notifyChange()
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
                    val generation=journal.begin(id,request)
                    if(cancelled.get()) {if(suspended)journal.suspend() else journal.pause();error(tr("Передача остановлена"))}
                    journal.network(context.getSystemService(android.net.ConnectivityManager::class.java).activeNetwork!=null)
                    store.withSshConfig(store.route(id)) { config ->
                        JSONObject(NativeBridge.driveTransfer(config.toString(),root.path,generation))
                    }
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
                if(transfer && !cancelled.get())runCatching{journal.pause()}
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
