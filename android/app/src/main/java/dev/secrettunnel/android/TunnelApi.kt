package dev.secrettunnel.android

import org.json.JSONObject

internal enum class CorePhase {STOPPED,STOPPING,CONNECTING,RECONNECTING,CONNECTED,FAILED}
internal data class CoreDnsTls(val serverName:String,val port:Int)
internal data class CoreDnsPolicy(val resolver:String,val domains:String,val tls:CoreDnsTls?) {
    fun json()=JSONObject().put("resolver",resolver).put("domains",domains).also {v->tls?.let{v.put("tls",JSONObject().put("server_name",it.serverName).put("port",it.port))}}
    companion object {fun decode(v:JSONObject)=CoreDnsPolicy(v.getString("resolver"),v.getString("domains"),v.optJSONObject("tls")?.let{CoreDnsTls(it.getString("server_name"),it.getInt("port"))})}
}
internal data class CoreSnapshot(val revision:Long,val generation:Long,val phase:CorePhase,val rx:Long,val tx:Long,val configuredDns:CoreDnsPolicy?,val activeDns:CoreDnsPolicy?,val error:DriveErrorCode?) {
    companion object {fun decode(raw:String):CoreSnapshot=decode(JSONObject(raw))
        fun decode(v:JSONObject):CoreSnapshot {
            check(v.getInt("version")==1)
            return CoreSnapshot(v.getLong("revision"),v.getLong("generation"),CorePhase.valueOf(v.getString("phase").uppercase()),v.getLong("rx"),v.getLong("tx"),v.optJSONObject("configured_dns")?.let(CoreDnsPolicy::decode),v.optJSONObject("active_dns")?.let(CoreDnsPolicy::decode),if(v.isNull("error"))null else DriveErrorCode.valueOf(v.getString("error").uppercase()))
        }
    }
}
internal data class CoreStatus(val snapshot:CoreSnapshot,val details:JSONObject) {
    val running get()=snapshot.phase==CorePhase.CONNECTED
}
internal object TunnelApi {
    private const val VERSION=1
    private fun call(action:JSONObject,service:Any?=null):JSONObject {
        NativeBridge.requireAvailable()
        return decode(NativeBridge.sessionApi(JSONObject().put("version",VERSION).put("action",action).toString(),service))
    }
    fun decode(raw:String):JSONObject {
        try {
            val response=JSONObject(raw)
            if(response.getInt("version")!=VERSION)throw DriveFailure(DriveErrorCode.UNSUPPORTED_VERSION,"Версия API туннеля не поддерживается. Обновите приложение.")
            val value=response.getJSONObject("value")
            if(response.getString("status")=="error")throw DriveFailure(DriveErrorCode.entries.firstOrNull{it.name.lowercase()==value.getString("code")}?:DriveErrorCode.INTERNAL,value.getString("message"))
            check(response.getString("status")=="ok");return value
        }catch(e:DriveFailure){throw e}catch(e:Exception){throw DriveFailure(DriveErrorCode.INTERNAL,"Не удалось обработать ответ ядра.")}
    }
    fun start(config:String,service:Any){call(JSONObject().put("op","start").put("config",JSONObject(config)),service)}
    fun stop(){call(JSONObject().put("op","stop"))}
    fun status():CoreStatus {
        val response=call(JSONObject().put("op","snapshot"));check(response.getString("kind")=="snapshot")
        val value=response.getJSONObject("data");val snapshot=CoreSnapshot.decode(value.getJSONObject("snapshot"))
        // Existing diagnostic renderers keep their projection; basic state has one owner.
        val details=value.getJSONObject("details").put("running",snapshot.phase==CorePhase.CONNECTED)
            .put("starting",snapshot.phase==CorePhase.CONNECTING||snapshot.phase==CorePhase.RECONNECTING)
            .put("rx",snapshot.rx).put("tx",snapshot.tx)
        return CoreStatus(snapshot,details)
    }
    fun check(config:String):String=call(JSONObject().put("op","check_agent").put("config",JSONObject(config))).getJSONObject("data").getString("summary")
    fun validateDns(policy:CoreDnsPolicy):CoreDnsPolicy=CoreDnsPolicy.decode(call(JSONObject().put("op","validate_dns").put("policy",policy.json())).getJSONObject("data").getJSONObject("policy"))
}
