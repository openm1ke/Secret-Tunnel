package dev.secrettunnel.android

import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test
import org.junit.Assert.*
import java.io.File

class DriveApiBridgeTest {
    @Test fun actualJniContractCodesAndOldJournalRemainCompatible() {
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val root=File(context.cacheDir,"typed-api-${System.nanoTime()}").apply{mkdirs()}
        try {
            val journal=File(root,"queue-recovery.json")
            val bytes="""{"version":1,"server":"old","enabled":false,"request":{"op":"run_queue"}}""".toByteArray()
            journal.writeBytes(bytes)
            val adapter=DriveQueueJournal(journal)
            assertFalse(adapter.read()!!.enabled);assertEquals(0L,adapter.read()!!.generation)
            assertArrayEquals(bytes,journal.readBytes())
            adapter.begin("old",DriveCommand.RunQueue)
            val conflict=assertThrows(DriveFailure::class.java){adapter.begin("other",DriveCommand.RunQueue)}
            assertEquals(DriveErrorCode.QUEUE_CONFLICT,conflict.code)
            adapter.pause();assertFalse(adapter.read()!!.enabled)
            val raw=NativeBridge.driveApi("{}",root.path,"""{"version":2,"action":{"op":"progress","cancel":false}}""")
            assertEquals(DriveErrorCode.UNSUPPORTED_VERSION,assertThrows(DriveFailure::class.java){DriveApi.decode(raw)}.code)
            val malformed=NativeBridge.driveApi("{}",root.path,"""{"version":1,"action":{"op":"execute","command":{"op":"page","password":"DO-NOT-ECHO"}}}""")
            assertFalse(malformed.contains("DO-NOT-ECHO"))
            assertEquals(DriveErrorCode.INVALID_REQUEST,assertThrows(DriveFailure::class.java){DriveApi.decode(malformed)}.code)
            adapter.clear();assertNull(adapter.read());assertNotNull(DriveApi.progress(root.path))
        }finally{root.deleteRecursively()}
    }
    @Test fun realSshCausesSurviveJni() {
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val fixture=File(context.filesDir,"drive-qa/server.json")
        org.junit.Assume.assumeTrue("Disposable loopback fixture required",fixture.isFile)
        val config=org.json.JSONObject(fixture.readText())
        assertEquals("127.0.0.1",config.getString("host"))
        assertTrue(config.getString("user").startsWith("stdriveqa"))
        val root=File(context.cacheDir,"typed-errors-${System.nanoTime()}").apply{mkdirs()}
        try {
            for ((field,value,code) in listOf(
                Triple("host_key_sha256","SHA256:incorrect-test-pin",DriveErrorCode.HOST_KEY_REJECTED),
                Triple("user","stdriveqa-nonexistent-account",DriveErrorCode.SSH_AUTHENTICATION),
                Triple("key_path",File(root,"missing-key").path,DriveErrorCode.KEY_UNAVAILABLE))) {
                val bad=org.json.JSONObject(config.toString()).put(field,value)
                val error=assertThrows(DriveFailure::class.java){DriveApi.execute(bad.toString(),root.path,DriveCommand.Page)}
                assertEquals(code,error.code)
            }
        }finally{root.deleteRecursively()}
    }

}
