package dev.secrettunnel.android

import org.junit.Test
import org.junit.Assert.*
import org.json.JSONObject

class DriveApiTest {
    private fun normalize(value:Any?):Any?=when(value) {
        is JSONObject->value.keys().asSequence().sorted().associateWith{normalize(value.get(it))}
        is org.json.JSONArray->(0 until value.length()).map{normalize(value.get(it))}
        is Number->value.toString()
        JSONObject.NULL->null
        else->value
    }
    private fun fixtures()=JSONObject(checkNotNull(javaClass.classLoader?.getResourceAsStream("drive-api-contract.json")).bufferedReader().use{it.readText()})
    @Test fun allCommandsAndCatalogChangesRoundTripWithoutLosingFields() {
        val commands=fixtures().getJSONArray("commands");assertEquals(27,commands.length())
        for(i in 0 until commands.length()) {
            val raw=commands.getJSONObject(i);val command=DriveCommand.decode(raw)
            assertEquals("Round trip ${command.operation}",normalize(raw),normalize(command.json()))
        }
    }
    @Test fun allResponseKindsAndStableFailureCodesDecode() {
        val responses=fixtures().getJSONArray("responses");var errors=0
        for(i in 0 until responses.length()) {
            val raw=responses.getJSONObject(i)
            if(raw.getString("status")=="error") {
                try{DriveApi.decode(raw.toString());fail("Expected typed error")}
                catch(e:DriveFailure){assertEquals(raw.getJSONObject("value").getString("code"),e.code.name.lowercase());errors++}
            }else {
                val output=DriveApi.decode(raw.toString())
                when(output) {
                    is DriveOutput.Page->{assertEquals("пример.txt",output.value.files.single().name);assertEquals(123L,output.value.revision!!.bytes);assertTrue(output.value.payloadJson().has("can_upload"))}
                    is DriveOutput.Progress->{assertTrue(output.value.total>=output.value.done)}
                    is DriveOutput.Recovery->{output.value?.let{assertEquals(DriveOperation.RUN_DOWNLOADS,it.request.operation);assertFalse(it.enabled)}}
                    else->assertNotNull(output.legacy())
                }
            }
        };assertEquals(DriveErrorCode.entries.size,errors)
    }
    @Test fun malformedOrFutureResponsesFailClosedAndSecretDescriptionIsRedacted() {
        for(raw in listOf("{}","{\"version\":1,\"status\":\"ok\",\"value\":{\"kind\":\"other\"}}")) {
            val error=assertThrows(DriveFailure::class.java){DriveApi.decode(raw)};assertEquals(DriveErrorCode.INTERNAL,error.code)
        }
        val future=assertThrows(DriveFailure::class.java){DriveApi.decode("{\"version\":2}")};assertEquals(DriveErrorCode.UNSUPPORTED_VERSION,future.code)
        assertFalse(DriveCommand.Export("/backup","DO-NOT-LOG").toString().contains("DO-NOT-LOG"))
        assertThrows(IllegalArgumentException::class.java){DriveSpec(1,listOf(1))}
        assertThrows(IllegalArgumentException::class.java){DriveControl.Begin("qa",DriveCommand.Import("/key","DO-NOT-PERSIST"))}
    }
}
