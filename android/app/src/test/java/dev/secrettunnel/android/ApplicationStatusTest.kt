package dev.secrettunnel.android

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ApplicationStatusTest {
    private val applied = AppliedApps(setOf("a","b"),setOf("a"),false)
    private fun state(pkg:String = "a", selected:Boolean = true, guard:Boolean = true,
                      active:Boolean = true, fresh:Boolean = true, rules:AppliedApps? = applied) =
        applicationStatus(pkg,selected,guard,active,fresh,rules,"Entry → Exit",true)

    @Test fun changingSelectionCannotChangeALiveRoute() {
        val added = state("c")
        assertTrue(added.pending)
        assertFalse(added.showTraffic)
        assertFalse(added.detail.contains("Exit"))
        val removed = state(selected = false)
        assertTrue(removed.pending)
        assertTrue(removed.showTraffic)
        assertEquals("Entry → Exit",removed.detail)
    }
    @Test fun guardIsReportedFromAppliedRules() {
        val desired = state("b")
        assertTrue(desired.pending)
        assertEquals(state("b",guard=false).guard,desired.guard)
        assertFalse(state().pending)
        assertNotEquals(desired.guard,state().guard)
        assertNotEquals(applied.summary(),applied.copy(managed=true).summary())
    }
    @Test fun staleStoppedOrRevokedCannotClaimTraffic() {
        for (row in listOf(state(active=false),state(fresh=false),state(rules=null))) {
            assertFalse(row.showTraffic)
            assertFalse(row.detail.contains("Exit"))
        }
    }
    @Test fun onlyCompleteFreshProbeCanSucceed() {
        val data = JSONObject("""{"report":{"checked_at":1000,"tcp":{"status":"passed"},"udp":{"status":"passed"},"dns":{"status":"passed"}}}""")
        val passed = probeSummary(data,1_000_000,300_000)
        assertNotNull(passed)
        assertNull(probeSummary(data,1_121_000,300_000))
        assertNull(probeSummary(data,990_000,300_000))
        assertNull(probeSummary(data.put("running",true),1_000_000,300_000))
        data.put("running",false)
        data.getJSONObject("report").remove("udp")
        assertNotEquals(passed,probeSummary(data,1_000_000,300_000))
        data.getJSONObject("report").getJSONObject("dns").put("status","failed")
        assertNotEquals(passed,probeSummary(data,1_000_000,300_000))
    }
}
