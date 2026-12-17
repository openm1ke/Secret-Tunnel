package dev.secrettunnel.android

import org.json.JSONArray
import org.json.JSONObject

/** Typed Drive domain. JSON is confined to this JNI codec and the catalog renderer projection. */
internal enum class DriveOperation(val wire:String) {
    ENQUEUE("enqueue"), RUN_QUEUE("run_queue"), ENQUEUE_DOWNLOADS("enqueue_downloads"), RUN_DOWNLOADS("run_downloads"),
    DISCARD_DOWNLOADS("discard_downloads"), LOCAL_QUEUE("local_queue"), DISCARD_QUEUE("discard_queue"), PAGE("page"), SETUP("setup"), BIND("bind"),
    EDIT("edit"), UPLOAD("upload"), RESUME("resume"), DISCARD("discard"), SAVE("save"), PURGE("purge"), EXPORT("export"), IMPORT("import");
    val transfer:Boolean get()=this in setOf(ENQUEUE,RUN_QUEUE,ENQUEUE_DOWNLOADS,RUN_DOWNLOADS)
    val download:Boolean get()=this in setOf(ENQUEUE_DOWNLOADS,RUN_DOWNLOADS,DISCARD_DOWNLOADS)
}
internal data class DriveSpec(val bytes:Long,val sha256:List<Int>) {
    init {require(bytes>=0&&sha256.size==32&&sha256.all{it in 0..255})}
    fun json()=JSONObject().put("bytes",bytes).put("sha256",JSONArray(sha256))
    companion object {fun decode(v:JSONObject)=DriveSpec(v.getLong("bytes"),v.getJSONArray("sha256").let{a->(0 until a.length()).map{a.getInt(it)}})}
}
internal data class DriveDownload(val id:String,val expected:DriveSpec,val name:String) {
    fun json()=JSONObject().put("id",id).put("expected",expected.json()).put("name",name)
    companion object {fun decode(v:JSONObject)=DriveDownload(v.getString("id"),DriveSpec.decode(v.getJSONObject("expected")),v.getString("name"))}
}
internal sealed class DriveCommand(val operation:DriveOperation) {
    class Enqueue(var sources:List<String>,val folder:String?=null):DriveCommand(DriveOperation.ENQUEUE)
    class Downloads(val files:List<DriveDownload>):DriveCommand(DriveOperation.ENQUEUE_DOWNLOADS)
    class Edit(val revision:DriveSpec,val change:DriveChange):DriveCommand(DriveOperation.EDIT)
    class Upload(val source:String,val name:String,val folder:String?,val version:String?,val revision:DriveSpec):DriveCommand(DriveOperation.UPLOAD)
    class Save(val id:String,val expected:DriveSpec,val destination:String):DriveCommand(DriveOperation.SAVE)
    class Purge(val id:String,val revision:DriveSpec):DriveCommand(DriveOperation.PURGE)
    class Export(val destination:String,val passphrase:String):DriveCommand(DriveOperation.EXPORT)
    class Import(val source:String,val passphrase:String):DriveCommand(DriveOperation.IMPORT)
    object RunQueue:DriveCommand(DriveOperation.RUN_QUEUE);object RunDownloads:DriveCommand(DriveOperation.RUN_DOWNLOADS)
    object DiscardDownloads:DriveCommand(DriveOperation.DISCARD_DOWNLOADS);object LocalQueue:DriveCommand(DriveOperation.LOCAL_QUEUE)
    object DiscardQueue:DriveCommand(DriveOperation.DISCARD_QUEUE);object Page:DriveCommand(DriveOperation.PAGE)
    object Setup:DriveCommand(DriveOperation.SETUP);object Bind:DriveCommand(DriveOperation.BIND)
    object Resume:DriveCommand(DriveOperation.RESUME);object Discard:DriveCommand(DriveOperation.DISCARD)
    final override fun toString()="DriveCommand(${operation.wire})"
    fun json():JSONObject=JSONObject().put("op",operation.wire).also{v->when(this){
        is Enqueue->v.put("sources",JSONArray(sources)).put("folder",folder?:JSONObject.NULL)
        is Downloads->v.put("files",JSONArray(files.map{it.json()}))
        is Edit->v.put("edit",JSONObject().put("revision",revision.json()).put("change",change.json()))
        is Upload->v.put("source",source).put("name",name).put("folder",folder?:JSONObject.NULL).put("version",version?:JSONObject.NULL).put("revision",revision.json())
        is Save->v.put("id",id).put("expected",expected.json()).put("destination",destination)
        is Purge->v.put("id",id).put("revision",revision.json())
        is Export->v.put("destination",destination).put("passphrase",passphrase)
        is Import->v.put("source",source).put("passphrase",passphrase)
        else->Unit
    }}
    companion object {
        fun decode(v:JSONObject):DriveCommand=when(DriveOperation.entries.first{it.wire==v.getString("op")}) {
            DriveOperation.ENQUEUE->Enqueue(v.getJSONArray("sources").strings(),v.stringOrNull("folder"))
            DriveOperation.ENQUEUE_DOWNLOADS->Downloads(v.getJSONArray("files").objects().map(DriveDownload::decode))
            DriveOperation.EDIT->v.getJSONObject("edit").let{Edit(DriveSpec.decode(it.getJSONObject("revision")),DriveChange.decode(it.getJSONObject("change")))}
            DriveOperation.UPLOAD->Upload(v.getString("source"),v.getString("name"),v.stringOrNull("folder"),v.stringOrNull("version"),DriveSpec.decode(v.getJSONObject("revision")))
            DriveOperation.SAVE->Save(v.getString("id"),DriveSpec.decode(v.getJSONObject("expected")),v.getString("destination"))
            DriveOperation.PURGE->Purge(v.getString("id"),DriveSpec.decode(v.getJSONObject("revision")))
            DriveOperation.EXPORT->Export(v.getString("destination"),v.getString("passphrase"))
            DriveOperation.IMPORT->Import(v.getString("source"),v.getString("passphrase"))
            DriveOperation.RUN_QUEUE->RunQueue;DriveOperation.RUN_DOWNLOADS->RunDownloads
            DriveOperation.DISCARD_DOWNLOADS->DiscardDownloads;DriveOperation.LOCAL_QUEUE->LocalQueue
            DriveOperation.DISCARD_QUEUE->DiscardQueue;DriveOperation.PAGE->Page;DriveOperation.SETUP->Setup
            DriveOperation.BIND->Bind;DriveOperation.RESUME->Resume;DriveOperation.DISCARD->Discard
        }
    }
}
internal sealed class DriveChange(val operation:String) {
    class Create(val name:String,val parent:String?):DriveChange("create")
    class RenameFolder(val id:String,val name:String):DriveChange("rename_folder")
    class MoveFolder(val id:String,val parent:String?):DriveChange("move_folder")
    class RemoveFolder(val id:String):DriveChange("remove_folder")
    class RenameFile(val id:String,val name:String):DriveChange("rename_file")
    class MoveFiles(val ids:List<String>,val parent:String?):DriveChange("move_files")
    class Trash(val ids:List<String>):DriveChange("trash");class Restore(val ids:List<String>):DriveChange("restore")
    class RestoreVersion(val id:String,val version:String):DriveChange("restore_version")
    class TrashVersion(val id:String,val version:String):DriveChange("trash_version")
    fun json():JSONObject=JSONObject().put("op",operation).also{v->when(this){
        is Create->v.put("name",name).put("parent",parent?:JSONObject.NULL)
        is RenameFolder->v.put("id",id).put("name",name);is MoveFolder->v.put("id",id).put("parent",parent?:JSONObject.NULL)
        is RemoveFolder->v.put("id",id);is RenameFile->v.put("id",id).put("name",name)
        is MoveFiles->v.put("ids",JSONArray(ids)).put("parent",parent?:JSONObject.NULL)
        is Trash->v.put("ids",JSONArray(ids));is Restore->v.put("ids",JSONArray(ids))
        is RestoreVersion->v.put("id",id).put("version",version);is TrashVersion->v.put("id",id).put("version",version)
    }}
    companion object {fun decode(v:JSONObject):DriveChange=when(v.getString("op")){
        "create"->Create(v.getString("name"),v.stringOrNull("parent"));"rename_folder"->RenameFolder(v.getString("id"),v.getString("name"))
        "move_folder"->MoveFolder(v.getString("id"),v.stringOrNull("parent"));"remove_folder"->RemoveFolder(v.getString("id"))
        "rename_file"->RenameFile(v.getString("id"),v.getString("name"));"move_files"->MoveFiles(v.getJSONArray("ids").strings(),v.stringOrNull("parent"))
        "trash"->Trash(v.getJSONArray("ids").strings());"restore"->Restore(v.getJSONArray("ids").strings())
        "restore_version"->RestoreVersion(v.getString("id"),v.getString("version"));"trash_version"->TrashVersion(v.getString("id"),v.getString("version"))
        else->error("Unknown Drive change")
    }}
}
internal data class DriveRecoveryIntent(val server:String,val enabled:Boolean,val request:DriveCommand,val generation:Long)
internal enum class DrivePhase {RUNNING,RETRYING,WAITING_NETWORK}
internal data class DriveRecoveryStatus(val phase:DrivePhase,val attempt:Int)
internal data class DriveQueueProgress(val completed:Int,val count:Int,val name:String)
internal data class DriveProgress(val busy:Boolean,val done:Long,val total:Long,val queue:DriveQueueProgress?,val recovery:DriveRecoveryStatus?)
internal enum class DriveErrorCode {INVALID_REQUEST,UNSUPPORTED_VERSION,INVALID_ENDPOINT,BUSY,CANCELLED,QUEUE_CONFLICT,RECOVERY_STATE,OPERATION_FAILED,INTERNAL,NETWORK_UNAVAILABLE,TIMEOUT,SSH_UNAVAILABLE,SSH_AUTHENTICATION,HOST_KEY_REJECTED,KEY_UNAVAILABLE,KEY_MISMATCH,AGENT_INCOMPATIBLE,SETUP_REQUIRED,NOT_FOUND,CONFLICT,QUOTA_EXCEEDED,INCOMPLETE,INTEGRITY,STORAGE,PERMISSION_DENIED}
internal class DriveFailure(val code:DriveErrorCode,message:String):Exception(message)
internal class DrivePage internal constructor(private val value:JSONObject) {
    val revision=value.optJSONObject("revision")?.let(DriveSpec::decode)
    val needsKey=value.getBoolean("needs_key")
    val canUpload=value.getBoolean("can_upload")
    val files=value.getJSONArray("files").objects().map {DriveFile(it.getString("id"),it.stringOrNull("name"),it.optJSONObject("expected")?.let(DriveSpec::decode))}
    /** Temporary renderer projection; no command is constructed from an untyped operation string. */
    fun payloadJson()=JSONObject(value.toString())
}
internal data class DriveFile(val id:String,val name:String?,val expected:DriveSpec?)
internal sealed class DriveOutput {
    class Page(val value:DrivePage):DriveOutput()
    class UploadQueue(val count:Int,val completed:Int,val totalBytes:Long,val completedBytes:Long,private val value:JSONObject):DriveOutput(){fun payloadJson()=JSONObject(value.toString())}
    class DownloadQueue(val count:Int,val completed:Int,private val value:JSONObject):DriveOutput(){fun payloadJson()=JSONObject(value.toString())}
    class Recovery(val value:DriveRecoveryIntent?):DriveOutput()
    class Progress(val value:DriveProgress):DriveOutput()
    class Key(val fingerprint:String,private val value:JSONObject):DriveOutput(){fun payloadJson()=JSONObject(value.toString())}
    class Setup(val drive:Boolean,val download:Boolean,val worker:Boolean):DriveOutput()
    class LocalQueue(val queued:Boolean,val pending:Boolean):DriveOutput()
    object Success:DriveOutput()
    fun legacy():JSONObject=when(this){
        is Page->value.payloadJson();is UploadQueue->payloadJson();is DownloadQueue->payloadJson();is Key->payloadJson()
        is Setup->JSONObject().put("drive",drive).put("download",download).put("worker",worker)
        is LocalQueue->JSONObject().put("queued",queued).put("pending",pending)
        Success->JSONObject().put("ok",true)
        else->error("Non-operation Drive output")
    }
}
internal sealed class DriveControl(val op:String) {
    object Read:DriveControl("read");object Pause:DriveControl("pause");object Suspend:DriveControl("suspend");object Clear:DriveControl("clear")
    class Begin(val server:String,val request:DriveCommand):DriveControl("begin"){init{require(request.operation.transfer)}}
    class Running(val server:String,val downloads:Boolean):DriveControl("running")
    class Network(val available:Boolean):DriveControl("network")
    fun json()=JSONObject().put("op",op).also {v->when(this){
        is Begin->v.put("server",server).put("request",request.json());is Running->v.put("server",server).put("downloads",downloads)
        is Network->v.put("available",available);else->Unit
    }}
}
internal object DriveApi {
    private const val VERSION=1
    fun execute(config:String,root:String,command:DriveCommand)=call(config,root,JSONObject().put("op","execute").put("command",command.json()))
    fun control(root:String,command:DriveControl)=call("{}",root,JSONObject().put("op","control").put("command",command.json()))
    fun transfer(config:String,root:String,generation:Long):DriveOutput {require(generation>=0);return call(config,root,JSONObject().put("op","transfer").put("generation",generation))}
    fun progress(root:String,cancel:Boolean=false)=(call("{}",root,JSONObject().put("op","progress").put("cancel",cancel)) as DriveOutput.Progress).value
    private fun call(config:String,root:String,action:JSONObject):DriveOutput {
        NativeBridge.requireAvailable()
        return decode(NativeBridge.driveApi(config,root,JSONObject().put("version",VERSION).put("action",action).toString()))
    }
    fun decode(raw:String):DriveOutput {
        try {
            val response=JSONObject(raw)
            if(response.getInt("version")!=VERSION)throw DriveFailure(DriveErrorCode.UNSUPPORTED_VERSION,"Версия API Drive не поддерживается. Обновите приложение.")
            val value=response.getJSONObject("value")
            if(response.getString("status")=="error")throw DriveFailure(DriveErrorCode.entries.firstOrNull{it.name.lowercase()==value.getString("code")}?:DriveErrorCode.INTERNAL,value.getString("message"))
            check(response.getString("status")=="ok")
            val data=value.optJSONObject("data")
            return when(value.getString("kind")){
                "page"->DriveOutput.Page(DrivePage(checkNotNull(data)))
                "upload_queue"->checkNotNull(data).let{DriveOutput.UploadQueue(it.getInt("count"),it.getInt("completed"),it.getLong("total_bytes"),it.getLong("completed_bytes"),it)}
                "download_queue"->checkNotNull(data).let{DriveOutput.DownloadQueue(it.getInt("count"),it.getInt("completed"),it)}
                "key"->checkNotNull(data).let{DriveOutput.Key(it.getJSONObject("key_info").getString("fingerprint"),it)}
                "setup"->checkNotNull(data).let{DriveOutput.Setup(it.getBoolean("drive"),it.getBoolean("download"),it.getBoolean("worker"))}
                "local_queue"->checkNotNull(data).let{DriveOutput.LocalQueue(it.getBoolean("queued"),it.getBoolean("pending"))}
                "success"->DriveOutput.Success
                "recovery"->DriveOutput.Recovery(data?.let{DriveRecoveryIntent(it.getString("server"),it.getBoolean("enabled"),DriveCommand.decode(it.getJSONObject("request")),it.getLong("generation"))})
                "progress"->checkNotNull(data).let {v->DriveOutput.Progress(DriveProgress(v.getBoolean("busy"),v.getLong("done"),v.getLong("total"),v.optJSONObject("queue")?.let{DriveQueueProgress(it.getInt("completed"),it.getInt("count"),it.getString("name"))},v.optJSONObject("recovery")?.let{DriveRecoveryStatus(DrivePhase.valueOf(it.getString("phase").uppercase()),it.getInt("attempt"))}))}
                else->throw DriveFailure(DriveErrorCode.INTERNAL,"Не удалось обработать ответ Drive.")
            }
        }catch(e:DriveFailure){throw e}catch(e:Exception){throw DriveFailure(DriveErrorCode.INTERNAL,"Не удалось обработать ответ Drive.")}
    }
}
private fun JSONObject.stringOrNull(name:String)=if(isNull(name))null else getString(name)
private fun JSONArray.strings()=(0 until length()).map{getString(it)}
private fun JSONArray.objects()=(0 until length()).map{getJSONObject(it)}
