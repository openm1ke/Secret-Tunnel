package dev.secrettunnel.android

import org.json.JSONObject
import java.io.File

/** Contains local paths/profile IDs only. SSH secrets stay in the existing vault. */
internal class DriveQueueJournal(private val file:File) {
    @Synchronized fun read():JSONObject? {
        if(!file.exists())return null
        val value=JSONObject(file.readText())
        check(value.getInt("version")==1 && value.getString("server").isNotBlank() &&
            value.getJSONObject("request").getString("op") in setOf("enqueue","run_queue","enqueue_downloads","run_downloads")) {"Invalid Drive recovery state"}
        return value
    }
    @Synchronized private fun write(value:JSONObject) {
        file.parentFile?.mkdirs()
        val temp=File(file.path+".tmp")
        temp.outputStream().use { out -> out.write(value.toString().toByteArray());out.fd.sync() }
        check(temp.renameTo(file)){"Could not save Drive recovery state"}
    }
    @Synchronized fun begin(server:String, request:JSONObject) {
        val previous=read()
        if(previous!=null) {
            check(previous.getString("server")==server){tr("Завершите очередь на другом сервере.")}
            val incoming=request.getString("op").contains("downloads")
            check(previous.getJSONObject("request").getString("op").contains("downloads")==incoming){tr("Завершите или отмените текущую очередь.")}
            if(request.getString("op")=="enqueue_downloads")previous.put("request",request)
            previous.put("enabled",true);write(previous)
        } else write(JSONObject().put("version",1).put("server",server).put("enabled",true).put("request",request))
    }
    @Synchronized fun running(server:String, downloads:Boolean=false) = write(JSONObject().put("version",1).put("server",server).put("enabled",read()?.optBoolean("enabled") ?: false).put("request",JSONObject().put("op",if(downloads)"run_downloads" else "run_queue")))
    @Synchronized fun pause() {read()?.let{write(it.put("enabled",false))}}
    @Synchronized fun clear() {check(!file.exists()||file.delete())}
}
