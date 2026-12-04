package dev.secrettunnel.android

import org.junit.Assert.*
import org.junit.Test

class TunnelStartPermitTest {
    @Test fun requiresFreshSingleUseAuthentication() {
        var now=100L;val permit=TunnelStartPermit { now }
        assertFalse(permit.consume(null));assertFalse(permit.consume("forged"))
        val first=permit.grant()
        assertFalse(permit.consume("forged"));assertEquals(first,permit.peek())
        assertTrue(permit.consume(first));assertNull(permit.peek());assertFalse(permit.consume(first))
        val expired=permit.grant();now+=60_000
        assertNull(permit.peek());assertFalse(permit.consume(expired))
        val stopped=permit.grant();permit.revoke();assertFalse(permit.consume(stopped))
        val old=permit.grant();val latest=permit.grant()
        assertFalse(permit.consume(old));assertTrue(permit.consume(latest))
    }
}
