package dev.secrettunnel.android

import org.junit.Assert.*
import org.junit.Test

class DnsSettingsTest {
    @Test fun neverAcceptsHostnamesOrAmbiguousAddresses() {
        for (value in listOf("dns.example.test","1.1.1.1:53","::1","01.1.1.1","0.0.0.0","224.0.0.1","255.255.255.255","240.0.0.1","1.2.3","1.2.3.999")) {
            assertTrue(value,runCatching { normalizeDnsResolver(value) }.isFailure)
        }
    }
    @Test fun aResolverOnTheExitLanIsAnExplicitTunnelDestination() {
        assertEquals("10.20.30.53",normalizeDnsResolver(" 10.20.30.53 "))
        assertEquals("127.0.0.1",normalizeDnsResolver("127.0.0.1"))
        assertEquals("169.254.1.53",normalizeDnsResolver("169.254.1.53"))
        assertEquals(DEFAULT_DNS_RESOLVER,normalizeDnsResolver(DEFAULT_DNS_RESOLVER))
    }
}
