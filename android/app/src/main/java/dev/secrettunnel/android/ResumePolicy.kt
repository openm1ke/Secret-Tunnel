package dev.secrettunnel.android

import org.json.JSONObject

/** Native elapsedRealtime includes sleep. Rust owns gap and idle policy, no timers. */
internal class ResumePolicy(private val minimumPauseMs:Long=90_000) {
    enum class Cause { MONITOR_PAUSE, ANDROID_IDLE }
    data class Resume(val cause:Cause,val durationMs:Long)
    private var state=CoreWakeState(null,null,null)
    private fun apply(event:JSONObject):CoreWakeDecision = CoreRecovery.wake(state,event,minimumPauseMs).also{state=it.state}
    fun observe(now:Long,idle:Boolean,canResume:Boolean):Resume? = apply(JSONObject().put("op","observe")
        .put("now",now).put("idle",idle).put("can_resume",canResume)).resume?.let{Resume(Cause.valueOf(it.cause.name),it.durationMs)}
    fun completed(now:Long){apply(JSONObject().put("op","completed").put("now",now))}
    fun connected(now:Long,idle:Boolean){apply(JSONObject().put("op","connected").put("now",now).put("idle",idle))}
}
