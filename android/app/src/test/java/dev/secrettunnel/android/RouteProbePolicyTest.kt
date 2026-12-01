package dev.secrettunnel.android

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class RouteProbePolicyTest {
    private fun report(at:Int,tcp:String="passed",udp:String="passed",ipv6:String="failed")=JSONObject("""{"checks":{"report":{"checked_at":$at,"tcp":{"status":"$tcp","detail":"timeout"},"udp":{"status":"$udp"},"dns":{"status":"passed"},"ipv6":{"status":"$ipv6"}}}}""")
    @Test fun polling_a_failed_report_is_not_another_failure_and_ipv6_is_optional(){
        val policy=RouteProbePolicy();policy.reset(0)
        assertFalse(policy.due(29999));assertTrue(policy.due(30000));assertFalse(policy.due(30001))
        assertNull(policy.result(report(1,tcp="failed")))
        repeat(30){assertNull(policy.result(report(1,tcp="failed")))}
        assertNull(policy.result(report(2)))
        assertNull(policy.result(report(3,udp="failed")))
        assertNotNull(policy.result(report(4,tcp="failed")))
        policy.reset(50000);assertNull(policy.result(report(5,tcp="failed")))
    }
}
