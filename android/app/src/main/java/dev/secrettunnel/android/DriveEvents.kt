package dev.secrettunnel.android

import android.os.Handler
import android.os.Looper
import androidx.annotation.Keep
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

internal enum class DriveQueueState { IDLE,QUEUED,RUNNING,RETRYING,WAITING_NETWORK,PAUSED,SUSPENDED,COMPLETED,FAILED }
internal data class DriveSnapshot(val revision:Long,val state:DriveQueueState,val server:String?,val generation:Long,val pending:Boolean,val automatic:Boolean,val error:DriveErrorCode?,val progress:DriveProgress) {
    companion object {
        fun decode(raw:String):DriveSnapshot {
            val v=JSONObject(raw)
            check(v.getInt("version")==1)
            val p=(DriveApi.decode(JSONObject().put("version",1).put("status","ok").put("value",JSONObject().put("kind","progress").put("data",v.getJSONObject("progress"))).toString()) as DriveOutput.Progress).value
            return DriveSnapshot(v.getLong("revision"),DriveQueueState.valueOf(v.getString("state").uppercase()),if(v.isNull("server"))null else v.getString("server"),v.getLong("generation"),v.getBoolean("pending"),v.getBoolean("automatic"),if(v.isNull("error"))null else DriveErrorCode.valueOf(v.getString("error").uppercase()),p)
        }
    }
}
/** Both native and main-thread delivery have one latest-value slot, never a packet queue. */
@Keep
internal class DriveEvents(root:String,private val receive:(DriveSnapshot)->Unit):AutoCloseable {
    private val main=Handler(Looper.getMainLooper())
    private val closed=AtomicBoolean(false)
    private val scheduled=AtomicBoolean(false)
    private val latest=AtomicReference<DriveSnapshot?>(null)
    private var revision = -1L
    private val handle:Long
    init {
        NativeBridge.requireAvailable()
        handle=NativeBridge.driveObserve(root,this)
        check(handle!=0L){tr("Не удалось обработать ответ Drive.")}
    }
    @Keep fun onDriveSnapshot(raw:String) {
        if(closed.get())return
        val value=runCatching{DriveSnapshot.decode(raw)}.getOrNull()?:return
        latest.set(value);schedule()
    }
    private fun schedule(){if(scheduled.compareAndSet(false,true))main.post {
        val value=latest.getAndSet(null);scheduled.set(false)
        if(!closed.get()&&value!=null&&value.revision>revision){revision=value.revision;receive(value)}
        if(!closed.get()&&latest.get()!=null)schedule()
    }}
    override fun close(){if(closed.compareAndSet(false,true)){NativeBridge.driveUnobserve(handle);latest.set(null)}}
}
