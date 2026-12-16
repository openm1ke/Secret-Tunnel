package dev.secrettunnel.android

import org.junit.Test
import org.junit.Assert.*
import org.json.JSONObject
import java.nio.file.Files

class DriveQueueJournalTest {
    @Test fun interruptedEnqueueIsRecoveredAndRunningIsNeverEnqueuedAgain() {
        val dir=Files.createTempDirectory("drive-journal").toFile()
        try {
            val file=dir.resolve("queue-recovery.json")
            val first=DriveQueueJournal(file)
            first.begin("qa",DriveCommand.decode(JSONObject().put("op","enqueue").put("sources",org.json.JSONArray(listOf("/private/file")))))
            val restarted=DriveQueueJournal(file)
            assertEquals("enqueue",restarted.read()!!.request.operation.wire)
            restarted.running("qa")
            // A stale caller after a crash must keep the durably acknowledged phase.
            DriveQueueJournal(file).begin("qa",DriveCommand.decode(JSONObject().put("op","enqueue").put("sources",org.json.JSONArray(listOf("/private/file")))))
            assertEquals("run_queue",first.read()!!.request.operation.wire)
            first.pause()
            first.running("qa")
            assertFalse(DriveQueueJournal(file).read()!!.enabled)
            first.begin("qa",DriveCommand.decode(JSONObject().put("op","run_queue")))
            assertTrue(first.read()!!.enabled)
            first.clear()
            assertNull(DriveQueueJournal(file).read())
        }finally{dir.deleteRecursively()}
    }
    @Test fun downloadQueueRetainsPauseAndPhaseAcrossRestart() {
        val dir=Files.createTempDirectory("drive-download-journal").toFile()
        try {
            val file=dir.resolve("queue-recovery.json");val journal=DriveQueueJournal(file)
            journal.begin("qa",DriveCommand.decode(JSONObject().put("op","run_downloads")))
            journal.pause();journal.running("qa",true)
            assertFalse(DriveQueueJournal(file).read()!!.enabled)
            assertEquals("run_downloads",journal.read()!!.request.operation.wire)
            assertThrows(DriveFailure::class.java){journal.begin("qa",DriveCommand.decode(JSONObject().put("op","enqueue").put("sources",org.json.JSONArray(listOf("/private/file")))))}
            journal.begin("qa",DriveCommand.decode(JSONObject().put("op","run_downloads")))
            assertTrue(journal.read()!!.enabled)
        }finally{dir.deleteRecursively()}
    }
}
