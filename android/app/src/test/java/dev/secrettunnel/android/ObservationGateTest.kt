package dev.secrettunnel.android
import org.junit.Assert.*
import org.junit.Test

class ObservationGateTest {
    @Test fun disabled_deduplicated_and_late_keys_do_not_break_sample_budget(){
        val gate=ObservationGate<Int>();gate.sample(1,0);assertFalse(gate.observe(1))
        gate.sample(1,1);repeat(16){assertTrue(gate.observe(it))};assertFalse(gate.observe(17));assertEquals(1,gate.omitted)
        gate.sample(1,1);assertFalse(gate.observe(1));assertTrue(gate.observe(17))
        gate.sample(2,1);assertTrue(gate.observe(1))
        gate.sample(2,2);assertTrue(gate.observe(1))
        gate.sample(2,0);assertFalse(gate.observe(100))
    }
}
