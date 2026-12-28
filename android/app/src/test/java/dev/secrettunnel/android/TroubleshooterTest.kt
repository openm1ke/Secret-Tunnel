package dev.secrettunnel.android

import java.io.File
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class TroubleshooterTest {
    private val catalog = listOf("../", "../../").map { File(it + "locales/troubleshooting.json") }.first { it.isFile }
    private val guide = Troubleshooter(JSONObject(catalog.readText()))
    private val report = JSONObject("""{"checked_at":999,"tcp":{"status":"passed"},"udp":{"status":"passed"},"dns":{"status":"passed"}}""")
    private val checks = JSONObject().put("report", report)
    private val status = JSONObject().put("checks", checks)

    private fun advice(topic: String = "app", phase: String = "Работает", confirmed: Boolean = true,
                       pending: Boolean = false, age: Long? = 10_000, configured: Boolean = true,
                       active: Boolean = true) =
        guide.diagnose(topic, configured, active, phase, confirmed, pending, status, 1_000_000, age)

    @Test fun onlyUseStructuredFailureForFailedConnections() {
        fun find(phase: String, code: CoreErrorCode) =
            guide.diagnose("server", true, true, phase, false, false, status, 1_000_000, null, code)
        assertEquals("Не удалось подтвердить подлинность сервера",
            find("Ошибка соединения", CoreErrorCode.HOST_KEY_REJECTED).title)
        assertEquals("Версия агента не подходит", find("Ошибка соединения", CoreErrorCode.AGENT_INCOMPATIBLE).title)
        assertEquals("Связь восстанавливается", find("Ожидание сети", CoreErrorCode.SSH_AUTHENTICATION).title)
        assertEquals("Нужно подтверждение", find("Ожидаем разблокировку", CoreErrorCode.KEY_UNAVAILABLE).title)
    }

    @Test fun topicsHaveDistinctActions() {
        assertEquals(6, guide.options.size)
        val expected = mapOf("calls" to "apps", "app" to "apps", "video" to "speed", "files" to "files",
            "drops" to "home", "server" to "servers")
        for (topic in guide.options.keys) assertEquals(expected[topic], advice(topic).action)
        assertFalse(advice("files").canCheck)
        assertFalse(advice("server").canCheck)
        assertEquals("files", advice("files", active = false).action)
        assertEquals("servers", advice(configured = false, active = false).action)
        assertEquals("home", advice(active = false).action)
    }

    @Test fun checkResultsExpireAndNeverCrossSessions() {
        assertEquals(1L, advice().age)
        assertNull(advice(age = null).age)
        assertNull(advice(age = 100).age)
        report.put("checked_at", 1006)
        assertNull(advice().age)
        report.put("checked_at", 879)
        assertNull(advice(age = 200_000).age)
        report.put("checked_at", 999)
        checks.put("running", true)
        assertTrue(advice().checking)
        assertNull(advice().age)
    }

    @Test fun distinguishProtocolFailuresAndRecovery() {
        report.remove("udp")
        assertEquals("Часть проверок не завершена", advice().title)
        report.put("udp", JSONObject().put("status","failed"))
        assertTrue(advice("calls").title.contains("UDP"))
        report.getJSONObject("dns").put("status","failed")
        assertEquals("settings", advice().action)
        assertEquals("apps", advice("calls").action)
        report.getJSONObject("tcp").put("status","failed")
        assertEquals("Ни одна проверка не получила ответа", advice("calls").title)
        assertEquals("Выбор приложений изменился", advice(pending = true).title)
        assertFalse(advice(phase = "Ожидание сети").canCheck)
        assertEquals("home", advice(confirmed = false).action)
        status.put("health", JSONObject().put("heartbeat","stale").put("rtt_ms", 600))
        assertEquals("Агент давно не отвечал", advice().title)
        assertNull(advice().rtt)
    }
}
