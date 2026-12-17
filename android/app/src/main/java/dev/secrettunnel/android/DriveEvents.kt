package dev.secrettunnel.android

import android.os.Handler
import android.os.Looper
import androidx.annotation.Keep
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/** Both native and main-thread delivery have one latest-value slot, never a packet queue. */
@Keep
internal class DriveEvents(root:String,private val receive:(DriveSnapshot)->Unit):AutoCloseable,DriveSnapshotCallback {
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
    @Keep override fun onDriveSnapshot(raw:String) {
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
