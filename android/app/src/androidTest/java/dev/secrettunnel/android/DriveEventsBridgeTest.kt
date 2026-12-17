package dev.secrettunnel.android
import androidx.annotation.Keep
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test
import org.junit.Assert.*
import java.io.File
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
class DriveEventsBridgeTest {
    @Keep class Sink {
        internal val values=LinkedBlockingQueue<DriveSnapshot>()
        @Keep fun onDriveSnapshot(raw:String){values.offer(DriveSnapshot.decode(raw))}
        internal fun await(state:DriveQueueState):DriveSnapshot {
            val deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(5)
            while(true){val v=values.poll((deadline-System.nanoTime()).coerceAtLeast(1),TimeUnit.NANOSECONDS)?:error("No $state snapshot");if(v.state==state)return v}
        }
    }
    @Test fun realJniEventsRestorePauseAndStopWithoutPolling(){
        NativeBridge.requireAvailable()
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val root=File(context.cacheDir,"drive-events-${System.nanoTime()}").apply{mkdirs()}
        val sink=Sink();var id=NativeBridge.driveObserve(root.path,sink)
        try {
            assertNotEquals(0L,id);assertFalse(sink.await(DriveQueueState.IDLE).progress.busy)
            val journal=DriveQueueJournal(File(root,"queue-recovery.json"))
            val generation=journal.begin("qa",DriveCommand.RunQueue)
            assertEquals(generation,sink.await(DriveQueueState.QUEUED).generation)
            journal.pause();val paused=sink.await(DriveQueueState.PAUSED);assertFalse(paused.automatic)
            NativeBridge.driveUnobserve(id);id=0;sink.values.clear()
            journal.begin("qa",DriveCommand.RunQueue)
            assertNull(sink.values.poll(200,TimeUnit.MILLISECONDS))
            journal.pause()
            id=NativeBridge.driveObserve(root.path,sink)
            assertFalse(sink.await(DriveQueueState.PAUSED).automatic)
        }finally{NativeBridge.driveUnobserve(id);root.deleteRecursively()}
    }
}
