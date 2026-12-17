package dev.secrettunnel.android
import org.junit.Test
import org.junit.Assert.*
import org.json.JSONArray
class DriveEventsTest {
    @Test fun allSnapshotStatesDecodeFromSharedRustContract(){
        val raw=checkNotNull(javaClass.classLoader?.getResourceAsStream("drive-events-contract.json")).bufferedReader().use{it.readText()}
        val values=JSONArray(raw);assertEquals(9,values.length())
        repeat(values.length()){i->val v=DriveSnapshot.decode(values.getJSONObject(i).toString());assertEquals(i.toLong(),v.revision);assertEquals(3L,v.generation)
            if(v.state==DriveQueueState.PAUSED)assertFalse(v.automatic)
            if(v.state==DriveQueueState.SUSPENDED)assertTrue(v.automatic)
            if(v.state==DriveQueueState.COMPLETED)assertEquals(2,v.progress.queue!!.completed)
        }
        assertThrows(Exception::class.java){DriveSnapshot.decode("{}")}
    }
}
