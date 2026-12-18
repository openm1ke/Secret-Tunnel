package dev.secrettunnel.android

import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Test
import org.junit.Assert.*

class CoreRecoveryBridgeTest {
    private fun canonical(value:Any?):Any?=when(value) {
        is JSONObject->value.keys().asSequence().associateWith{canonical(value.get(it))}
        is Number->value.toLong()
        JSONObject.NULL->null
        else->value
    }
    @Test fun sharedDecisionsThroughActualJni() {
        val raw=InstrumentationRegistry.getInstrumentation().context.assets.open("recovery-contract.json").bufferedReader().use{it.readText()}
        val cases=JSONObject(raw).getJSONArray("cases")
        for(index in 0 until cases.length()) {
            val case=cases.getJSONObject(index)
            val result=JSONObject(NativeBridge.recoveryPolicy(case.getJSONObject("request").toString()))
            assertEquals(case.getString("name"),canonical(case.getJSONObject("expected")),canonical(result))
        }
    }
    @Test fun healthyObservationNeverClearsTerminalFailure() {
        val policy=RecoveryPolicy()
        policy.failed("permission denied",0)
        policy.healthy(1000);policy.healthy(20000)
        assertTrue(policy.needsUser)
        policy.reset();assertFalse(policy.needsUser)
    }
    @org.junit.Test fun typedCauseOverridesMisleadingDiagnosticText() {
        org.junit.Assert.assertFalse(CoreRecovery.terminal(DriveFailure(DriveErrorCode.TIMEOUT,"permission denied")))
        org.junit.Assert.assertTrue(CoreRecovery.terminal(DriveFailure(DriveErrorCode.SSH_AUTHENTICATION,"network timeout")))
        org.junit.Assert.assertTrue(CoreRecovery.terminal(DriveFailure(DriveErrorCode.HOST_KEY_REJECTED,"temporarily unavailable")))
    }

    @org.junit.Test fun nativeStartPreservesMissingKeyCauseAndSnapshot() {
        val port=java.net.ServerSocket(0).use{it.localPort}
        val config=org.json.JSONObject().put("host","127.0.0.1").put("port",9).put("user","fixture")
            .put("key_path","/missing-${java.util.UUID.randomUUID()}.key").put("host_key_sha256","SHA256:fixture")
            .put("socks_port",port).put("new_session",true)
        try {
            try {TunnelApi.start(config.toString(),Any());org.junit.Assert.fail("missing key accepted")}
            catch(error:DriveFailure){org.junit.Assert.assertEquals(DriveErrorCode.KEY_UNAVAILABLE,error.code)}
            org.junit.Assert.assertEquals(DriveErrorCode.KEY_UNAVAILABLE,TunnelApi.status().snapshot.error)
        }finally{TunnelApi.stop()}
    }

}
