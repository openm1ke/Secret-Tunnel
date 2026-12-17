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
}
