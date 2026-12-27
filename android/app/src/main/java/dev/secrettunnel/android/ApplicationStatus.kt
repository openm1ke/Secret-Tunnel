package dev.secrettunnel.android

/** A successful VpnService establishment, independent of later edits to SettingsStore. */
internal data class AppliedApps(
    val packages: Set<String>,
    val guarded: Set<String>,
    val managed: Boolean,
) {
    fun pending(pkg: String, selected: Boolean, guard: Boolean): Boolean =
        (pkg in packages) != selected || (selected && (pkg in guarded) != guard)

    fun summary(): String {
        val count = if (managed) packages.size else guarded.size
        return tr("В туннеле: {0} · С блокировкой при обрыве: {1}", packages.size, count)
    }
}

internal data class ApplicationStatus(
    val title: String, val detail: String, val guard: String, val pending: Boolean,
    val showTraffic: Boolean = false,
)

internal fun applicationStatus(
    pkg: String, selected: Boolean, guard: Boolean, active: Boolean, confirmed: Boolean,
    applied: AppliedApps?, route: String, hasTraffic: Boolean,
): ApplicationStatus {
    val outside = tr("Правило для этого приложения не задано. Другие системные правила могут влиять на соединение.")
    if (!active) return ApplicationStatus(
        if (selected) tr("Выбрано для туннеля") else tr("Не выбрано"),
        if (selected) tr("Подключите туннель на экране «Обзор».") else outside,
        if (!selected) "" else if (guard) tr("Блокировка при восстановлении выбрана.")
            else tr("Блокировка при восстановлении не выбрана."), false)
    if (applied == null) return ApplicationStatus(tr("Проверяем состояние"), tr("Применение правил пока не подтверждено."), "", false)
    val pending = applied.pending(pkg, selected, guard)
    if (pkg !in applied.packages) return ApplicationStatus(tr("Вне текущего туннеля"),
        if (selected) tr("Приложение добавлено после подключения или недоступно.") else outside, "", pending)
    val protection = when {
        applied.managed -> tr("При запуске Android включил Always-on для выбранных приложений.")
        pkg in applied.guarded -> tr("Блокировка при восстановлении включена, пока Android поддерживает VPN.")
        else -> tr("Блокировка при восстановлении не выбрана.")
    }
    if (!confirmed) return ApplicationStatus(tr("Передача не подтверждена"),
        tr("Правило применено. Ожидаем подключения и свежих данных."), protection, pending)
    return ApplicationStatus(if (hasTraffic) tr("Есть трафик за сеанс") else tr("Правило применено"),
        route.ifBlank { tr("Маршрут уточняется") }, protection, pending, true)
}

// Timestamps have second precision. The first second may still contain a previous session.
internal fun currentProbeAge(report: org.json.JSONObject?, now: Long, sessionAge: Long?): Long? {
    val checked = report?.optLong("checked_at") ?: return null
    if (sessionAge == null || checked <= (now - sessionAge) / 1000) return null
    return (now - checked * 1000).takeIf { it in -5000..120_000 }?.coerceAtLeast(0)
}

internal fun probeSummary(checks: org.json.JSONObject?, now: Long, sessionAge: Long?): String? {
    if (checks?.optBoolean("running") == true) return null
    val report = checks?.optJSONObject("report") ?: return null
    if (currentProbeAge(report, now, sessionAge) == null) return null
    val outcomes = listOf("tcp", "udp", "dns").map { report.optJSONObject(it)?.optString("status") }
    return when {
        outcomes.all { it == "passed" } -> tr("TCP, UDP и DNS отвечают")
        "failed" in outcomes -> tr("Есть ошибки. Откройте диагностику.")
        else -> tr("Некоторые проверки не завершены")
    }
}
