package dev.secrettunnel.android

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceNameTest {
    @Test fun namesMatchAgentLimits() {
        for (name in listOf(" Телевизор (зал) ", "TV-1_2.0", "Я".repeat(40), "𐐀".repeat(40)))
            assertTrue(validDeviceName(name))
        for (name in listOf(" ", "А".repeat(41), "TV/1", "TV\n2", "a\u202Eb"))
            assertFalse(validDeviceName(name))
    }
}
