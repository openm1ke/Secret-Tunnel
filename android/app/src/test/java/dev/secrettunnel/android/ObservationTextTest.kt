package dev.secrettunnel.android
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ObservationTextTest {
    @Test fun redacted_unknown_and_cached_uid_are_not_presented_as_proven_ssh(){
        val snapshot=JSONObject("""{"redacted":true,"events":[{"id":1,"at_ms":1,"source":"vpn","protocol":"UDP","application":"Probe","uid":1234,"identity":"uid_cache","destination_hidden":true,"destination":null,"port":443,"channel":"unknown","rule":{"id":"hidden"},"outcome":"observed"}]}""")
        val text=ObservationText.describe(snapshot)
        assertTrue(text.contains("Назначение скрыто"));assertTrue(text.contains("UID из кэша"));assertTrue(text.contains("SSH не подтверждён"))
        assertFalse(text.contains("Основной SSH"));assertFalse(text.contains("null"))
    }
    @Test fun sources_and_ambiguous_names_remain_distinct(){
        val snapshot=JSONObject("""{"events":[{"id":1,"at_ms":1,"source":"socks","protocol":"TCP","identity":"unknown","destination":"203.0.113.7","channel":"main","name":{"source":"dns_hint","names":["one.example","two.example"],"ambiguous":true}}]}""")
        val text=ObservationText.describe(snapshot)
        assertTrue(text.contains("DNS-подсказка: несколько имён"));assertTrue(text.contains("Приложение неизвестно"))
        assertFalse(ObservationText.describe(snapshot,"other").contains("203.0.113.7"))
        assertTrue(ObservationText.describe(snapshot,"tcp").contains("203.0.113.7"))
        assertFalse(ObservationText.describe(snapshot,"udp").contains("203.0.113.7"))
    }
}
