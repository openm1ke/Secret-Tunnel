package dev.secrettunnel.android

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ConnectionTransportTest {
    @Test fun noPayloadIsNotPresentedAsAConnectionFailure() {
        val result = ConnectionTransport.describe(JSONObject("""{"heartbeat":"confirmed","ack_age_ms":100,"rtt_ms":17,"payload_age_ms":null,"active_flows":0,"flow_limit":256}"""))
        assertTrue(result.contains("Получены"))
        assertTrue(result.contains("Нет данных в этом сеансе"))
        assertTrue(result.contains("0 из 256"))
        assertFalse(result.contains("Нет свежего подтверждения"))
    }

    @Test fun staleAgentQueuesAreNotPresentedAsCurrent() {
        val h = JSONObject("""{"heartbeat":"stale","payload_age_ms":7000,"peer":{"fresh":false,"queues":{"send_bytes":424242}}}""")
        val result = ConnectionTransport.describe(h)
        assertTrue(result.contains("Нет свежего подтверждения"))
        assertTrue(result.contains("7 с назад"))
        assertTrue(result.contains("Показатели агента устарели"))
        assertFalse(result.contains("424242"))
    }

    @Test fun priorityChannelAndImmutableSessionRouteStayDistinct() {
        val status = JSONObject("""{"health":{"heartbeat":"confirmed"},"priority_udp_ssh":{"health":{"heartbeat":"checking"}}}""")
        val result = ConnectionTransport.describeSession(status, listOf("Entry", "Exit"))
        assertTrue(result.contains("Маршрут сеанса: Entry → Exit"))
        assertTrue(result.contains("Основной SSH\nПодтверждения heartbeat · Получены"))
        assertTrue(result.contains("Отдельный SSH для UDP\nПодтверждения heartbeat · Ожидаем первое"))
    }
}
