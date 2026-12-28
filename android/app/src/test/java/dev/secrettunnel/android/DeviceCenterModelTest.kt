package dev.secrettunnel.android

import org.junit.Assert.*
import org.junit.Test

class DeviceCenterModelTest {
    private val hop = SshEndpoint(ServerProfile("a","A","relay.example",22,"user"),"SHA256:"+"a".repeat(43))
    private val exit = SshEndpoint(ServerProfile("b","B","exit.example",22,"user"),"SHA256:"+"b".repeat(43))

    @Test fun controlRequiresSameAccountAndHostKey() {
        val key = hop.copy(profile=hop.profile.copy(id="other"))
        assertTrue(matchesControl(hop,key))
        assertFalse(matchesControl(hop,hop))
        assertFalse(matchesControl(hop,key.copy(fingerprint=exit.fingerprint)))
        assertFalse(matchesControl(hop,key.copy(profile=key.profile.copy(port=2022))))
        assertFalse(matchesControl(hop,key.copy(profile=key.profile.copy(user="another"))))
        assertFalse(matchesControl(hop,key.copy(profile=key.profile.copy(host="elsewhere.example"))))
    }

    @Test fun grantsAreIndependentEvenWithIdenticalModelAndName() {
        val direct=CenterAccess("b","B","id1","Phone","","","Model",false,listOf(exit),null,true)
        val via=direct.copy(profile="c",route="A → B",path=listOf(hop,exit))
        val relay=direct.copy(profile="a",route="A",relay=true,path=listOf(hop),target="exit.example" to 22)
        val other=direct.copy(id="id2")
        val rows=preferredRoutes(listOf(via,direct,relay,other))
        assertEquals(listOf(via,other,relay),rows)
        assertEquals(listOf(direct),preferredRoutes(listOf(via,direct)))
    }
}
