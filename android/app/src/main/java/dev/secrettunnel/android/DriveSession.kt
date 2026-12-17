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
    var serviceChanged: (() -> Unit)? = null
    var snapshot:DriveSnapshot?=null
    private var operationLabel=""
    val cancelled=java.util.concurrent.atomic.AtomicBoolean(false)
    @Volatile private var suspended=false
    var abandoned=false
    var readyExport: Pair<File,String>? = null
    var waitingExport: Pair<File,String>? = null
    var pickerUpload = true
    var versionTarget: String? = null
    var backupPhrase = ""
    private val main = Handler(Looper.getMainLooper())
    private val observers=linkedMapOf<Any,()->Unit>()
    private var events:DriveEvents?=null
    // Activity and service share one ordered source; independent streams must not
    // overwrite a newer session snapshot with a late revision from another worker.
    @androidx.annotation.MainThread
    fun observe(changed:()->Unit):AutoCloseable {
        val token=Any();observers[token]=changed
        try {
            if(events==null){snapshot=null;events=DriveEvents(root.path){value->
                snapshot=value;observers.values.toList().forEach{it()}
            }}else changed()
        }catch(error:Exception){observers.remove(token);throw error}
        return AutoCloseable{
            observers.remove(token)
            if(observers.isEmpty()){events?.close();events=null}
        }
    }
    fun progressText():String {
        val value=snapshot?:return message
        val p=value.progress
        if(!p.busy)return message
        if(value.state==DriveQueueState.PAUSED||value.state==DriveQueueState.SUSPENDED)return tr("Передача остановлена")
        if(value.state==DriveQueueState.WAITING_NETWORK)return tr("Ожидаем сеть. Очередь сохранена.")
        if(value.state==DriveQueueState.RETRYING)return tr("Связь прервана. Повтор {0} из {1}",p.recovery?.attempt?:0,3)
        val text=if(p.total>0)tr("Передано {0} из {1}",android.text.format.Formatter.formatShortFileSize(context,p.done),android.text.format.Formatter.formatShortFileSize(context,p.total)) else ""
        return p.queue?.let{tr("Завершено {0} из {1}",it.completed,it.count)+"\n"+it.name+"\n"+text}?:text.ifEmpty{operationLabel}
    }
    fun inputDirectory(id:String=server)=File(root,"imports/"+java.security.MessageDigest.getInstance("SHA-256").digest(id.toByteArray()).joinToString(""){ "%02x".format(it) })
    private fun notifyChange() { main.post { changed?.invoke();serviceChanged?.invoke() } }
    val journal = DriveQueueJournal(File(root, "queue-recovery.json"))
    fun pause() {
        suspended=false;cancelled.set(true);journal.pause()
        if (busy) DriveApi.progress(root.path,true)
    }
    fun suspendForSystem() {
        suspended=true;cancelled.set(true);journal.suspend()
    }
    fun resumeSaved() {
        val job=journal.read() ?: return
        server=job.server;run(tr("Восстанавливаем очередь…"),job.request)
    }
    fun restore() {
        val job=runCatching{journal.read()}.getOrNull() ?: return
        if (!busy && job.enabled) {
            server=job.server
            run(tr("Восстанавливаем очередь…"),job.request)
        }
    }
    fun run(label: String, request: DriveCommand, input: (() -> Unit)? = null, export: Pair<File,String>? = null, cleanup:(()->Unit)?=null) {
        if (busy || server.isEmpty()) {cleanup?.invoke();return}
        val id = server
        val transfer=request.operation.transfer
        suspended=false;cancelled.set(false); busy = true; transferring=transfer; message = label; operationLabel=label; snapshot=null; notifyChange()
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
                        DriveApi.transfer(config.toString(),root.path,generation)
                    }
                } else store.withSshConfig(store.route(id)) {
                    DriveApi.execute(it.toString(),root.path,request)
                }
                if(request.operation==DriveOperation.DISCARD || (request.operation==DriveOperation.DISCARD_DOWNLOADS && journal.read()?.request?.operation?.download==true))journal.clear()
                if (request.operation == DriveOperation.PAGE) { page = (value as DriveOutput.Page).value.payloadJson(); message = "" }
                else if (export != null) { readyExport = export; message = tr("Файл готов к сохранению.") }
                else {
                    val refreshed = store.withSshConfig(store.route(id)) {
                        (DriveApi.execute(it.toString(),root.path,DriveCommand.Page) as DriveOutput.Page).value.payloadJson()
                    }
                    page = refreshed; message = tr("Готово")
                }
            } catch (error: Exception) {
                if (request.operation == DriveOperation.PAGE) page = null
                if(transfer && !cancelled.get())runCatching{journal.pause()}
                message = ConnectionMessages.describe(error.message ?: tr("Не удалось выполнить файловую операцию."))
                export?.first?.delete()
                if(request.operation in setOf(DriveOperation.ENQUEUE,DriveOperation.RUN_QUEUE,DriveOperation.DISCARD,DriveOperation.ENQUEUE_DOWNLOADS,DriveOperation.RUN_DOWNLOADS))runCatching{
                    page=store.withSshConfig(store.route(id)){(DriveApi.execute(it.toString(),root.path,DriveCommand.Page) as DriveOutput.Page).value.payloadJson()}
                }
            } finally {
                val last=page
                if(last!=null&&last.isNull("queue")&&journal.read()==null)inputDirectory(id).deleteRecursively()
                cleanup?.invoke();transferring=false; busy = false; if(abandoned){readyExport?.first?.delete();readyExport=null}; notifyChange() }
        }.start()
    }
    companion object {
        @Volatile private var instance:DriveSession?=null
        fun get(context:Context):DriveSession = instance ?: synchronized(this) {
            instance ?: DriveSession(context.applicationContext).also{instance=it}
        }
    }
    fun refresh() = run(tr("Читаем каталог…"), DriveCommand.Page)
}
