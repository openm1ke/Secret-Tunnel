package dev.secrettunnel.android

import org.json.JSONObject

/** State is owned by the service worker; Rust is a stateless decision reducer. */
internal object CoreRecovery {
    private fun call(action:JSONObject):JSONObject {
        NativeBridge.requireAvailable()
        val raw=NativeBridge.recoveryPolicy(JSONObject().put("version",1).put("action",action).toString())
        return TunnelApi.decode(raw)
    }
    fun retry(state:CoreRetryState,event:JSONObject,maxFailures:Int?):CoreRetryDecision {
        val value=call(JSONObject().put("policy","retry").put("state",state.json()).put("event",event)
            .put("max_failures",maxFailures?:JSONObject.NULL))
        require(value.getString("kind")=="retry")
        return CoreRetryDecision.decode(value.getJSONObject("data"))
    }
    fun wake(state:CoreWakeState,event:JSONObject,minimumPauseMs:Long):CoreWakeDecision {
        val value=call(JSONObject().put("policy","wake").put("state",state.json()).put("event",event)
            .put("minimum_pause_ms",minimumPauseMs))
        require(value.getString("kind")=="wake")
        return CoreWakeDecision.decode(value.getJSONObject("data"))
    }
    fun terminal(error:Exception):Boolean {
        if(error is DriveFailure){
            val value=call(JSONObject().put("policy","classify").put("code",error.code.name.lowercase()))
            require(value.getString("kind")=="terminal");return value.getBoolean("data")
        }
        return terminal(error.message.orEmpty())
    }
    fun terminal(error:String):Boolean {
        val value=call(JSONObject().put("policy","classify_legacy").put("error",error))
        require(value.getString("kind")=="terminal")
        return value.getBoolean("data")
    }
}
