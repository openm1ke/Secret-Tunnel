package dev.secrettunnel.android

import org.json.JSONObject
import java.io.File

/** Thin JNI adapter. Rust owns durable intent, migration and recovery policy. */
internal class DriveQueueJournal(file:File) {
    private val root=checkNotNull(file.parentFile).path
    private fun call(request:JSONObject):JSONObject? {
        NativeBridge.requireAvailable()
        val raw=NativeBridge.driveControl(root,request.toString())
        if(raw=="null")return null
        val result=JSONObject(raw)
        check(!result.has("error")){result.optString("error")}
        return result
    }
    fun read()=call(JSONObject().put("op","read"))
    fun begin(server:String, request:JSONObject):Long = checkNotNull(call(JSONObject().put("op","begin").put("server",server).put("request",request))).getLong("generation")
    fun running(server:String,downloads:Boolean=false) {call(JSONObject().put("op","running").put("server",server).put("downloads",downloads))}
    fun pause() {call(JSONObject().put("op","pause"))}
    fun suspend() {call(JSONObject().put("op","suspend"))}
    fun clear() {call(JSONObject().put("op","clear"))}
    fun network(available:Boolean) {call(JSONObject().put("op","network").put("available",available))}
}
