package dev.secrettunnel.android

import android.os.SystemClock
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.view.ViewCompat
import java.util.Locale

/** All labels remain outside the artwork, including errors and long route names. */
internal class PhoneOverview(
    private val ui: PhoneUi,
    private val firstRun: Boolean,
    private val configuredRoute: String,
    profileName: String,
    private val selectedCount: Int,
    private val guardedCount: Int,
    private val navigate: (String) -> Unit,
    val action: Button,
    private val reveal: () -> Unit,
) {
    private val palette = ui.palette
    private val scene = TunnelLandscape(ui.context, palette.isDark)
    private val title = ui.title("", 26)
    private val subtitle = ui.title("", 14, palette.muted, false)
    val notice = ui.title("", 14, palette.error, false)
    private val profile = ui.row("servers", profileName, configuredRoute) { navigate("proxies") }
    private val shortcuts = ui.surface()
    private val status = ui.surface()
    private val apps = ui.row("apps", tr("Приложения")) { navigate("apps") }
    private val exit = ui.row("catalog", tr("Выход в интернет")) { reveal() }
    private val divider = View(ui.context).apply { setBackgroundColor(palette.border) }
    private val rates = LinearLayout(ui.context)
    val down = ui.title("", 19)
    val up = ui.title("", 19)
    val downTotal = ui.title("", 12, palette.muted, false)
    val upTotal = ui.title("", 12, palette.muted, false)
    var setupAction = firstRun
        private set

    fun attach(body: LinearLayout) = with(ui) {
        val hero = surface()
        val sky = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(palette.sky)
            setPadding(0, dp(23), 0, 0)
        }
        title.gravity = Gravity.CENTER
        title.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        ViewCompat.setAccessibilityHeading(title, true)
        subtitle.gravity = Gravity.CENTER
        subtitle.fontFeatureSettings = "tnum"
        for (caption in listOf(title, subtitle)) caption.setPadding(dp(16), 0, dp(16), 0)
        sky.addView(title, space())
        sky.addView(subtitle, space(6))
        sky.addView(scene, space(2))
        hero.addView(sky)
        notice.visibility = View.GONE
        notice.setPadding(dp(16), dp(14), dp(16), 0)
        notice.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        hero.addView(notice)
        hero.addView(profile, space(2))
        action.minimumHeight = dp(54)
        action.textSize = 17f
        hero.addView(action, space(12).apply {
            marginStart = dp(14)
            marginEnd = dp(14)
            bottomMargin = dp(14)
        })
        body.addView(hero, space(4))

        if (firstRun) {
            shortcuts.addView(row("import", tr("Импортировать"), tr("QR-код, ссылка или файл")) { navigate("import") })
            line(shortcuts)
            shortcuts.addView(row("servers", tr("Настроить вручную"), tr("Адрес сервера и SSH-ключ")) { navigate("servers") })
            line(shortcuts)
            shortcuts.addView(row("catalog", tr("Каталог серверов"), tr("Подобрать хостинг")) { navigate("catalog") })
            body.addView(shortcuts, space(16))
        }

        rates.background = palette.panel(palette.surface, dp(20).toFloat(), palette.border)
        rates.setPadding(dp(4), dp(14), dp(4), dp(14))
        rates.gravity = Gravity.CENTER
        fun metric(name: String, ink: Int, speed: TextView, total: TextView) = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            speed.fontFeatureSettings = "tnum"
            speed.gravity = Gravity.CENTER
            total.gravity = Gravity.CENTER
            addView(ui.title(name, 13, ink).apply { gravity = Gravity.CENTER }, space())
            addView(speed, space(5))
            addView(total, space(3))
        }
        val narrow = context.resources.configuration.let { it.screenWidthDp / it.fontScale < 325 }
        rates.orientation = if (narrow) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
        fun slot() = if (narrow) space() else LinearLayout.LayoutParams(0, -2, 1f)
        rates.addView(metric(tr("↓  Загрузка"), palette.receive, down, downTotal), slot())
        if (!narrow) rates.addView(View(context).apply { setBackgroundColor(palette.border) }, LinearLayout.LayoutParams(1, dp(48)))
        rates.addView(metric(tr("↑  Отправка"), palette.upload, up, upTotal), slot().apply { if (narrow) topMargin = dp(14) })
        body.addView(rates, space(12))
        status.addView(apps)
        status.addView(divider, LinearLayout.LayoutParams(-1, 1).apply { marginStart = dp(64) })
        status.addView(exit)
        body.addView(status, space(12))
    }

    private fun TextView.show(value: String) {
        if (text.toString() != value) text = value
    }

    fun showExit(value: String) {
        exit.describe(value)
    }

    fun refresh(
        phase: String, checking: Boolean, pendingTrust: Boolean, message: String,
        ready: Boolean, nextAction: String, confirmed: Boolean, rate: TrafficMeter.Rate,
    ) {
        val active = TunnelVpnService.active
        val error = !active && phase.contains("Ошибка")
        val starting = active && !confirmed && phase != "Остановка"
        val setup = firstRun && !active && !checking && !pendingTrust && !TunnelVpnService.awaitingUnlock
        setupAction = setup
        val headline = when {
            checking -> tr("Проверяем сервер")
            pendingTrust -> tr("Подтвердите ключ сервера")
            confirmed -> tr("Подключено")
            phase == "Работает" && active -> tr("Проверяем соединение")
            active -> tr(phase)
            error -> tr("Не удалось подключиться")
            setup -> tr("Ваш первый туннель")
            ready -> tr("Готов к подключению")
            else -> tr("Настройте подключение")
        }
        val caption = when {
            checking -> tr("Проверка SSH")
            pendingTrust -> tr("Сверьте отпечаток в открытом диалоге")
            confirmed -> sessionDuration() ?: tr("Туннель работает")
            active -> tr("Туннель SSH")
            error -> tr("Проверьте настройки сервера")
            setup -> tr("Понадобятся SSH-сервер и ключ")
            else -> tr("Через туннель пойдут выбранные приложения")
        }
        title.show(headline)
        subtitle.show(caption)
        notice.show(message)
        notice.setTextColor(if (error) palette.error else palette.muted)
        notice.visibility = if (message.isEmpty()) View.GONE else View.VISIBLE
        scene.show(when {
            confirmed -> TunnelLogo.State.ON
            starting || checking -> TunnelLogo.State.CONNECTING
            else -> TunnelLogo.State.OFF
        }, rate)
        profile.visibility = if (setup) View.GONE else View.VISIBLE
        profile.describe(when {
            confirmed -> TunnelVpnService.connectedRoute.joinToString(" → ").ifBlank { tr("Маршрут уточняется") }
            active -> TunnelVpnService.routeTarget.joinToString(" → ").ifBlank { tr("Маршрут уточняется") }
            else -> configuredRoute
        })
        action.show(if (setup) tr("Настроить подключение") else nextAction)
        shortcuts.visibility = if (setup) View.VISIBLE else View.GONE
        rates.visibility = if (confirmed) View.VISIBLE else View.GONE
        status.visibility = if (setup) View.GONE else View.VISIBLE
        apps.describe(when {
            !active -> tr("Выбрано: {0} · С блокировкой при обрыве: {1}", selectedCount, guardedCount)
            confirmed && TunnelVpnService.interceptionActive -> TunnelVpnService.appliedApps?.summary()
                ?: tr("Применение правил пока не подтверждено.")
            TunnelVpnService.appliedApps != null -> tr("Правила применены. Ожидаем соединения.")
            else -> tr("Применение правил пока не подтверждено.")
        })
        exit.visibility = if (confirmed) View.VISIBLE else View.GONE
        divider.visibility = exit.visibility
    }

    private fun sessionDuration(): String? {
        val start = TunnelVpnService.sessionBeganAt ?: return null
        val seconds = ((SystemClock.elapsedRealtime() - start) / 1000).coerceAtLeast(0)
        return String.format(Locale.ROOT, "%02d:%02d:%02d", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }
}
