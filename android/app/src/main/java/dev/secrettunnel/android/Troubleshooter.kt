package dev.secrettunnel.android

import org.json.JSONObject

/** Only observations enter the shared decision table. No logs, credentials or profile names. */
internal class Troubleshooter(document: JSONObject) {
    private data class Rule(val requirements: List<String>, val title: String, val step: String, val action: String)
    data class Advice(val title: String, val step: String, val action: String,
                      val canCheck: Boolean, val checking: Boolean, val age: Long?, val rtt: Long?)
    private val topics = document.getJSONObject("topics")
    val options = topics.keys().asSequence().associateWith { topics.getString(it) }
    private val rules = document.getJSONArray("rules").let { rows ->
        List(rows.length()) { index ->
            val item = rows.getJSONObject(index)
            val keys = item.getJSONArray("when")
            Rule(List(keys.length()) { keys.getString(it) }, item.getString("title"),
                item.getString("step"), item.getString("action"))
        }
    }

    fun diagnose(topic: String, configured: Boolean, active: Boolean, phase: String, confirmed: Boolean,
                 pending: Boolean, status: JSONObject, now: Long, sessionAge: Long?, error: CoreErrorCode? = null): Advice {
        val facts = mutableSetOf(topic)
        if (phase.contains("Ошибка")) {
            facts.add("failed")
            error?.let { facts.add("error." + it.wire) }
        }
        when {
            phase == "Ожидаем разблокировку" -> facts.add("unlock")
            !active -> facts.add(if (configured) "offline" else "empty")
            phase in setOf("Смена сети", "Переподключение", "Восстановление", "Ожидание сети") -> facts.add("recovering")
            phase != "Работает" -> facts.add("busy")
            !confirmed -> facts.add("unconfirmed")
            pending -> facts.add("pending")
        }
        val live = confirmed && active && phase == "Работает"
        val health = if (live) status.optJSONObject("health") else null
        if (health?.optString("heartbeat") == "stale") facts.add("agentLate")
        val rtt = health?.takeIf { it.optString("heartbeat") == "confirmed" }
            ?.optLong("rtt_ms", -1)?.takeIf { it >= 0 }
        if (rtt != null && rtt >= 300) facts.add("high")
        val checks = if (live) status.optJSONObject("checks") else null
        val checking = checks?.optBoolean("running") == true
        val report = checks?.optJSONObject("report")
        val age = if (checking) null else currentProbeAge(report, now, sessionAge)?.div(1000)
        when {
            checking -> facts.add("checking")
            report == null || age == null -> facts.add("missing")
            else -> {
                val keys = listOf("tcp", "udp", "dns")
                for (key in keys) when (report.optJSONObject(key)?.optString("status")) {
                    "failed" -> facts.add(key)
                    "passed" -> Unit
                    else -> facts.add("incomplete")
                }
                if (facts.containsAll(keys)) facts.add("failedAll")
            }
        }
        val rule = rules.first { facts.containsAll(it.requirements) }
        return Advice(rule.title, rule.step, rule.action, live && topic != "files" && topic != "server",
            checking, age, rtt)
    }
}
