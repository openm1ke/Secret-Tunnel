package dev.secrettunnel.android

/** A cached key alone must never authorize another manual start. */
internal class TunnelStartPermit(private val now:()->Long) {
    private var token:String?=null
    private var deadline=0L
    @Synchronized fun grant():String=java.util.UUID.randomUUID().toString().also { token=it;deadline=now()+60_000 }
    @Synchronized fun peek():String?=token?.takeIf { now()<deadline }
    @Synchronized fun consume(value:String?):Boolean {
        if(value==null||value!=peek())return false
        revoke();return true
    }
    @Synchronized fun revoke() { token=null;deadline=0 }
}

internal object TunnelStartAuthorization {
    private val permit=TunnelStartPermit { android.os.SystemClock.elapsedRealtime() }
    fun grant()=permit.grant()
    fun peek()=permit.peek()
    fun consume(value:String?)=permit.consume(value)
    fun revoke()=permit.revoke()
}
