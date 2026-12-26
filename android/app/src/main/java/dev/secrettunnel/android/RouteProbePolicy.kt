package dev.secrettunnel.android

import org.json.JSONObject

/** A result is one probe, regardless of how often the UI/service polls it. */
internal class RouteProbePolicy {
    companion object {
        // A handover, a pending start or a stopped engine alone cannot
        // change the selected route. Rust still enforces the switch cooldown.
        fun preferReserve(
            status: CoreSnapshot, currentLink: Boolean, established: Boolean,
            primaryHops: Int, reserveAvailable: Boolean
        ) = status.phase == CorePhase.FAILED &&
            status.error == CoreErrorCode.TRANSPORT_HEARTBEAT_TIMEOUT &&
            currentLink && established && primaryHops > 1 && reserveAvailable
    }

    private var cursor=0L
    private var failures=0
    private var nextAt=0L
    fun reset(now:Long){cursor=0;failures=0;nextAt=now+30_000}
    fun due(now:Long):Boolean {if(now<nextAt)return false;nextAt=now+30_000;return true}
    fun result(status:JSONObject):String? {
        val report=status.optJSONObject("checks")?.optJSONObject("report")?:return null
        val at=report.optLong("checked_at")
        if(at<=cursor)return null
        cursor=at
        val failed=listOf("tcp","udp","dns").firstOrNull{report.optJSONObject(it)?.optString("status")=="failed"}
        if(failed==null){failures=0;return null}
        failures++
        return if(failures>=2)"ROUTE_DATA_FAILED: ${failed.uppercase()}: ${report.optJSONObject(failed)?.optString("detail")}" else null
    }
}
