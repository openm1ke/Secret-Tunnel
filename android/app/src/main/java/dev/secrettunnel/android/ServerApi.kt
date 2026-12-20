package dev.secrettunnel.android

import org.json.JSONObject

/** Blocking SSH calls belong on the host's worker. Credentials are not commands. */
class ServerApi(private val transport:CoreNativeTransport) {
    class Failure(val code:CoreErrorCode,val stage:CoreAgentStage?,message:String):Exception(message)
    private fun <T> call(config:String,action:JSONObject,archive:String="",decode:(JSONObject)->T):T {
        val request=JSONObject().put("version",CoreWire.VERSION).put("action",action)
        try {
            val reply=JSONObject(transport.serverApi(config,request.toString(),archive))
            require(CoreWire.integer(reply,"version",65535)==CoreWire.VERSION.toLong())
            val value=reply.getJSONObject("value")
            if(reply.getString("status")=="error") {
                val stage=if(reply.isNull("stage"))null else CoreAgentStage.fromWire(reply.getString("stage"))
                throw Failure(CoreErrorCode.fromWire(value.getString("code")),stage,value.getString("message"))
            }
            require(reply.getString("status")=="ok")
            return decode(value)
        } catch(e:Failure){throw e}
        catch(e:Exception){throw Failure(CoreErrorCode.INTERNAL,null,"Не удалось обработать ответ ядра.")}
    }
    fun inspect(config:String,id:String,updates:Boolean)=
        call(config,JSONObject().put("op","inspect").put("id",id).put("include_updates",updates)){
            MonitorSnapshot.decode(it).also { s -> require(s.schema==1) }
        }
    fun cancel(id:String)=call("",JSONObject().put("op","cancel").put("id",id)){it.getBoolean("cancelled")}
    fun download(version:String)=call("",JSONObject().put("op","download").put("version",version)){CoreAgentDownload.decode(it)}
    fun check(config:String,id:String?=null)=call(config,JSONObject().put("op","check").put("id",id)){CoreAgentReport.decode(it)}
    fun install(config:String,version:String,archive:String)=
        call(config,JSONObject().put("op","install").put("version",version),archive){
            CoreAgentReport.decode(it).also { r -> require(r.stage==CoreAgentStage.COMPLETE&&r.installed==version) }
        }
    fun diagnostics()=call("",JSONObject().put("op","diagnostics")){CoreDiagnostics.decode(it)}
}
