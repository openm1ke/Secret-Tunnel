package dev.secrettunnel.android

import android.content.Context
import org.json.JSONObject
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** One bounded private record survives a successful reconnect or a manual restart. */
internal data class RecoveryEvent(
    val atMs: Long,
    val cause: String,
    val resumeCause: String = "",
    val pauseMs: Long = 0,
    val attempts: Int = 0,
    val result: String = "pending",
    val durationMs: Long = 0,
    val error: String = "",
) {
    fun json() = JSONObject().put("version", 1).put("at_ms", atMs).put("cause", cause)
        .put("resume_cause", resumeCause).put("pause_ms", pauseMs).put("attempts", attempts)
        .put("result", result).put("duration_ms", durationMs)
        .put("error", error.filterNot(Char::isISOControl).take(500))

    fun summary(): String {
        val reason = when (cause) {
            "resume" -> tr("Пробуждение Android")
            "network" -> tr("Смена или потеря сети")
            "ssh" -> tr("Остановка SSH")
            "engine" -> tr("Остановка обработчика пакетов")
            else -> tr("Подключение SSH")
        }
        val outcome = when (result) {
            "restored" -> tr("Восстановлено за {0} с · попыток: {1}", durationMs / 1000, attempts)
            "needs_user" -> tr("Нужна проверка настроек")
            "cancelled" -> tr("Остановлено пользователем")
            "waiting_network" -> tr("Ожидаем сеть")
            else -> tr("Восстанавливаем · попыток: {0}", attempts)
        }
        val time = DateTimeFormatter.ofPattern("dd.MM HH:mm:ss", Locale.ROOT)
            .withZone(ZoneId.systemDefault()).format(Instant.ofEpochMilli(atMs))
        return "$time · $reason\n$outcome"
    }

    companion object {
        fun parse(text: String): RecoveryEvent? = runCatching {
            require(text.length <= 2048)
            val data = JSONObject(text)
            require(data.optInt("version") == 1 && data.optLong("at_ms") > 0)
            RecoveryEvent(data.getLong("at_ms"), data.getString("cause"),
                data.optString("resume_cause"), data.optLong("pause_ms"), data.optInt("attempts"),
                data.optString("result"), data.optLong("duration_ms"), data.optString("error").take(500))
        }.getOrNull()
    }
}

internal object RecoveryDiagnostics {
    private const val KEY = "last_recovery"
    fun latest(context: Context): RecoveryEvent? =
        context.getSharedPreferences("diagnostics", Context.MODE_PRIVATE).getString(KEY, null)?.let(RecoveryEvent::parse)

    fun save(context: Context, event: RecoveryEvent) {
        val value = event.json().toString()
        context.getSharedPreferences("diagnostics", Context.MODE_PRIVATE).edit().putString(KEY, value).apply()
        android.util.Log.i("SecretTunnelRecovery", value)
    }
}
