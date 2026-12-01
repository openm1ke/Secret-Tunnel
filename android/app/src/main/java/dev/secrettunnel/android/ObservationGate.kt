package dev.secrettunnel.android

/** Limits diagnostic work independently of packet forwarding and UID accounting. */
internal class ObservationGate<K> {
    private var token=0L
    private var session=0L
    private val seen=linkedSetOf<K>()
    private var remaining=0
    var omitted=0
        private set
    fun sample(nextSession:Long,nextToken:Long) {
        if(session!=nextSession || token!=nextToken)seen.clear()
        session=nextSession;token=nextToken;remaining=if(token>0)16 else 0;omitted=0
    }
    fun observe(key:K):Boolean {
        if(token==0L || key in seen)return false
        if(remaining==0){omitted++;return false}
        remaining--
        if(seen.size>=1024)seen.remove(seen.first())
        seen.add(key)
        return true
    }
}
