package dev.secrettunnel.android

import org.junit.Assert.*
import org.junit.Test

class DnsSettingsTest {
    @Test fun adGuardPresetEnablesVerifiedDotAndSelectedDnsWithoutChangingOtherDefaults() {
        val policy=dnsPresetPolicy(ADGUARD_DNS_RESOLVER,false,false)
        assertEquals(ADGUARD_DNS_RESOLVER,policy.getString("resolver"))
        assertEquals("selected",policy.getString("domains"))
        assertEquals(ADGUARD_DNS_TLS_NAME,policy.getJSONObject("tls").getString("server_name"))
        assertEquals(853,policy.getJSONObject("tls").getInt("port"))
        assertTrue(isAdGuardDns(ADGUARD_DNS_RESOLVER,true,ADGUARD_DNS_TLS_NAME,853))
        assertFalse(isAdGuardDns(ADGUARD_DNS_RESOLVER,true,"wrong.example",853))
        val old=dnsPresetPolicy(DEFAULT_DNS_RESOLVER,false,false)
        assertEquals("system",old.getString("domains"));assertFalse(old.has("tls"))
        val next=dnsPresetPolicy("9.9.9.9",true,true)
        assertEquals("dns.quad9.net",next.getJSONObject("tls").getString("server_name"))
        assertTrue(runCatching {dnsPresetPolicy("127.0.0.1",false,false)}.isFailure)
    }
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
    @Test fun dotForcesSelectedDnsAndRejectsBadTlsEndpoints() {
        val plain=dnsPolicyJson("1.1.1.1",false,"",853)
        assertFalse(plain.has("tls"));assertEquals("system",plain.getString("domains"))
        val tls=dnsPolicyJson("1.1.1.1",false,"one.one.one.one",853)
        assertEquals("selected",tls.getString("domains"));assertEquals(853,tls.getJSONObject("tls").getInt("port"))
        for(name in listOf("", "https://dns.test", "dns..test", "-dns.test", "dns-.test", "dns.test:853")) {
            assertTrue(runCatching{validateDnsTls(name,853)}.isFailure)
        }
        assertTrue(runCatching{validateDnsTls("dns.test",0)}.isFailure)
        assertTrue(runCatching{validateDnsTls("dns.test",65536)}.isFailure)
    }
}
