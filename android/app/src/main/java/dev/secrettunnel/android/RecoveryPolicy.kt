package dev.secrettunnel.android

import org.json.JSONObject

/** Worker-owned facade; retry deadlines and stable-session rules live in Rust. */
class RecoveryPolicy(private val maxFailures:Int?=null) {
    enum class Action { HEALTHY, WAIT, RECONNECT_SSH, RESTART_ENGINE, NEEDS_USER }
    private var state=CoreRetryState(0,0,false,null)
    val failures:Int get()=state.failures
    val nextAttemptAt:Long get()=state.nextAttemptAt
    val needsUser:Boolean get()=state.needsUser
    private fun apply(event:JSONObject):CoreRetryDecision = CoreRecovery.retry(state,event,maxFailures).also{state=it.state}
    fun reset(){apply(JSONObject().put("op","reset"))}
    fun healthy(now:Long){apply(JSONObject().put("op","healthy").put("now",now))}
    fun action(now:Long,ssh:Boolean,engine:Boolean):Action = Action.valueOf(apply(JSONObject().put("op","poll")
        .put("now",now).put("ssh",ssh).put("engine",engine)).action.name)
    fun failed(error:Exception,now:Long){apply(JSONObject().put("op","failed").put("now",now).put("terminal",CoreRecovery.terminal(error)))}
    fun failed(error:String,now:Long){apply(JSONObject().put("op","failed").put("now",now).put("terminal",terminal(error)))}
    fun delay(now:Long):Long=apply(JSONObject().put("op","delay").put("now",now)).delayMs
    companion object {fun terminal(error:Exception)=CoreRecovery.terminal(error);fun terminal(error:String)=CoreRecovery.terminal(error)}
}

// A backup route has its own probe deadlines. Never stretch its checks or
// the retry schedule, including the stability window after a failed attempt.
internal fun canSlowMonitor(
    delay: Long, forwarding: Boolean, failures: Int, needsUser: Boolean,
    interactive: Boolean, hasBackup: Boolean
): Boolean = delay == 1000L && forwarding && failures == 0 && !needsUser && !interactive && !hasBackup
