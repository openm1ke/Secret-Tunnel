package dev.secrettunnel.android

import org.json.JSONObject

internal object ConnectionTransport {
    private fun age(ms: Long?) = when {
        ms == null -> tr("Нет данных в этом сеансе")
        ms < 1000 -> tr("Менее секунды назад")
        else -> tr("{0} с назад", ms / 1000)
    }
    private fun JSONObject.number(key: String) = if (isNull(key) || !has(key)) null else optLong(key)
    private fun queues(q: JSONObject) = tr("отправка {0} / {1}, приём {2} / {3}",
        TrafficMeter.bytes(q.optLong("send_bytes").toDouble()), TrafficMeter.bytes(q.optLong("send_budget").toDouble()),
        TrafficMeter.bytes(q.optLong("receive_bytes").toDouble()), TrafficMeter.bytes(q.optLong("receive_budget").toDouble()))

    fun describe(h: JSONObject): String = buildString {
        val confirmation = when (h.optString("heartbeat")) {
            "confirmed" -> tr("Получены")
            "checking" -> tr("Ожидаем первое")
            "stale" -> tr("Нет свежего подтверждения")
            else -> tr("Недоступны")
        }
        append(tr("Подтверждения heartbeat") + " · " + confirmation)
        h.number("rtt_ms")?.let { append(tr(" · RTT {0} мс", it)) }
        h.number("ack_age_ms")?.let { append("\n" + tr("Последнее подтверждение") + " · " + age(it)) }
        append("\n" + tr("Последние данные") + " · " + age(h.number("payload_age_ms")))
        append("\n" + tr("Соединения") + " · " + tr("{0} из {1}", h.optInt("active_flows"), h.optInt("flow_limit")))
        h.optJSONObject("queues")?.let { append("\n" + tr("Очередь клиента") + " · " + queues(it)) }
        val peer = h.optJSONObject("peer")
        val peerQueues = peer?.optJSONObject("queues")
        val peerText = when {
            peer == null -> tr("Ещё не получены")
            !peer.optBoolean("fresh") -> tr("Показатели агента устарели")
            peerQueues == null -> tr("Ещё не получены")
            else -> queues(peerQueues)
        }
        append("\n" + tr("Очередь агента") + " · " + peerText)
        if (h.optLong("rejected_total") > 0) append("\n" + tr("Отказов по лимиту за сеанс") + " · " + h.optLong("rejected_total"))
    }

    fun describeSession(status: JSONObject, route: List<String>): String = buildString {
        if (route.isNotEmpty()) append(tr("Маршрут сеанса: {0}", route.joinToString(" → ")) + "\n\n")
        status.optJSONObject("health")?.let { append(tr("Основной SSH") + "\n" + describe(it)) }
        status.optJSONObject("priority_udp_ssh")?.optJSONObject("health")?.let {
            append("\n\n" + tr("Отдельный SSH для UDP") + "\n" + describe(it))
        }
        append("\n\n" + tr("Heartbeat проверяет ответ агента, а не доступность сайтов. Время данных учитывает все потоки туннеля, включая проверки. Простой без данных — нормальное состояние."))
    }
}
