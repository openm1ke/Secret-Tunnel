package dev.secrettunnel.android

import android.animation.ValueAnimator
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.RippleDrawable
import android.view.Gravity
import android.view.View
import android.view.animation.DecelerateInterpolator
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.view.ViewCompat
import kotlin.math.roundToInt

internal fun Context.isTunnelTelevision() = BuildConfig.FLAVOR == "tv" ||
    packageManager.hasSystemFeature(android.content.pm.PackageManager.FEATURE_LEANBACK) ||
    resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_TYPE_MASK ==
        android.content.res.Configuration.UI_MODE_TYPE_TELEVISION

internal fun Context.dip(unit: Int) = (resources.displayMetrics.density * unit).roundToInt()

internal fun View.enterPhonePage() {
    if (!ValueAnimator.areAnimatorsEnabled()) return
    alpha = .45f
    translationY = context.dip(7).toFloat()
    animate().alpha(1f).translationY(0f).setDuration(190).setInterpolator(DecelerateInterpolator()).start()
}

internal fun Palette.feedback(context: Context, fill: Int, radius: Int, stroke: Int = 0, ink: Int = accent): RippleDrawable {
    val r = context.dip(radius).toFloat()
    return RippleDrawable(ColorStateList.valueOf((ink and 0xffffff) or 0x24000000),
        panel(fill, r, stroke), panel(Color.WHITE, r))
}

internal class PhoneUi(val context: Context, val palette: Palette) {
    fun dp(value: Int) = context.dip(value)
    fun space(top: Int = 0) = LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(top) }

    fun title(value: String, size: Int, color: Int = palette.text, strong: Boolean = true) = TextView(context).apply {
        text = value
        textSize = size.toFloat()
        includeFontPadding = false
        setTextColor(color)
        typeface = when {
            !strong -> Typeface.DEFAULT
            size >= 20 -> Typeface.DEFAULT_BOLD
            else -> Typeface.create("sans-serif-medium", Typeface.NORMAL)
        }
        if (size >= 20) letterSpacing = -.025f
    }

    fun surface() = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        background = palette.panel(palette.surface, dp(20).toFloat(), palette.border)
        clipToOutline = true
    }

    fun iconButton(kind: String, name: String, action: () -> Unit) = FrameLayout(context).apply {
        background = palette.feedback(context, Color.TRANSPARENT, 24)
        contentDescription = name
        tooltipText = name
        minimumHeight = dp(48)
        minimumWidth = dp(48)
        addView(NavigationIcon(context, kind, palette.text), FrameLayout.LayoutParams(dp(23), dp(23), Gravity.CENTER))
        isFocusable = true
        setOnClickListener { action() }
    }

    fun row(kind: String, title: String, subtitle: String = "", action: () -> Unit) =
        PhoneRow(this, kind, title, subtitle, action)

    fun line(parent: LinearLayout, inset: Int = 64) {
        parent.addView(View(context).apply { setBackgroundColor(palette.border) },
            LinearLayout.LayoutParams(-1, 1).apply { marginStart = dp(inset) })
    }

    fun style(button: Button, primary: Boolean = false, danger: Boolean = false) {
        val ink = if (danger) palette.error else if (primary) palette.onAccent else palette.accent
        button.apply {
            isAllCaps = false
            stateListAnimator = null
            elevation = 0f
            minWidth = 0
            minimumWidth = 0
            minHeight = dp(48)
            minimumHeight = dp(48)
            textSize = if (primary) 16f else 15f
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            letterSpacing = 0f
            setPadding(dp(12), dp(11), dp(12), dp(11))
            background = palette.feedback(context, if (primary) palette.accent else palette.raised, 14, ink = ink)
            setTextColor(ink)
        }
    }

    val tabs get() = listOf(
        "home" to tr("Обзор"), "apps" to tr("Приложения"), "files" to tr("Файлы"),
        "servers" to tr("Серверы"), "more" to tr("Ещё"),
    )

    fun navigation(current: String, onTab: (String) -> Unit) = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        setPadding(dp(6),dp(5),dp(6),dp(4))
        setBackgroundColor(palette.surface)
        for ((id, name) in tabs) {
            val active = current == id
            val ink = if (active) palette.accent else palette.muted
            val destination = LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                minimumHeight = dp(56)
                contentDescription = name
                isSelected = active
                tag = "tab:$id"
                isFocusable = true
                background = palette.feedback(context, if (active) palette.raised else Color.TRANSPARENT, 17)
                addView(NavigationIcon(context, id, ink), LinearLayout.LayoutParams(dp(23),dp(23)))
                addView(title(name, 11, ink, active).apply {
                    maxLines = 1
                    gravity = Gravity.CENTER
                    setPadding(dp(1),dp(5),dp(1),0)
                    setAutoSizeTextTypeUniformWithConfiguration(9,12,1,android.util.TypedValue.COMPLEX_UNIT_DIP)
                }, LinearLayout.LayoutParams(-1, dp(24)))
                setOnClickListener { onTab(id) }
            }
            addView(destination, LinearLayout.LayoutParams(0,-2,1f))
        }
    }

    fun empty(icon: String, heading: String, explanation: String, caption: String, action: () -> Unit) =
        surface().apply {
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(dp(18), dp(28), dp(18), dp(18))
            addView(FrameLayout(context).apply {
                background = palette.panel(palette.raised, dp(22).toFloat())
                addView(NavigationIcon(context, icon, palette.accent), FrameLayout.LayoutParams(dp(36), dp(36), Gravity.CENTER))
            }, LinearLayout.LayoutParams(dp(68), dp(68)))
            addView(title(heading, 21).apply { gravity = Gravity.CENTER }, space(14))
            addView(title(explanation, 15, palette.muted, false).apply { gravity = Gravity.CENTER }, space(10))
            addView(Button(context).apply {
                text = caption
                style(this, primary = true)
                setOnClickListener { action() }
            }, space(20))
        }

    fun steps(step: Int, count: Int) = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        contentDescription = tr("Шаг {0} из {1}", step, count)
        for (i in 1..count) {
            addView(View(context).apply {
                background = palette.panel(if (i <= step) palette.accent else palette.border, dp(4).toFloat())
            }, LinearLayout.LayoutParams(0, dp(5), 1f).apply { if (i > 1) marginStart = dp(6) })
        }
    }

    fun section(text: String) = title(text, 14, palette.muted).apply {
        ViewCompat.setAccessibilityHeading(this, true)
        setPadding(dp(4), dp(10), 0, dp(8))
    }
}

internal class PhoneRow(
    ui: PhoneUi, kind: String, name: String, detail: String, action: () -> Unit,
) : LinearLayout(ui.context) {
    val title = ui.title(name, 16)
    val subtitle = ui.title(detail, 13, ui.palette.muted, false)
    val arrow = NavigationIcon(context, "next", ui.palette.muted)

    init {
        orientation = HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        val palette = ui.palette
        minimumHeight = ui.dp(58)
        background = palette.feedback(context, Color.TRANSPARENT, 12)
        setPadding(ui.dp(15), ui.dp(12), ui.dp(14), ui.dp(12))
        val icon = FrameLayout(context).apply {
            background = palette.panel(palette.raised, ui.dp(11).toFloat())
            addView(NavigationIcon(context, kind, palette.accent), FrameLayout.LayoutParams(ui.dp(21), ui.dp(21), Gravity.CENTER))
        }
        addView(icon, LayoutParams(ui.dp(36), ui.dp(36)))
        val captions = LinearLayout(context).apply {
            orientation = VERTICAL
            addView(title)
            addView(subtitle, ui.space(3))
        }
        addView(captions, LayoutParams(0, -2, 1f).apply {
            marginStart = ui.dp(12)
            marginEnd = ui.dp(6)
        })
        addView(arrow, LayoutParams(ui.dp(17), ui.dp(17)))
        isFocusable = true
        describe(detail)
        setOnClickListener { action() }
    }

    fun describe(detail: String) {
        val shown = if (detail.isEmpty()) GONE else VISIBLE
        if (subtitle.visibility != shown) subtitle.visibility = shown
        if (subtitle.text.toString() != detail) subtitle.text = detail
        if (contentDescription?.toString() != title.text.toString()) contentDescription = title.text
        ViewCompat.setStateDescription(this, detail.ifEmpty { null })
    }

    fun expand(open: Boolean) {
        if (ValueAnimator.areAnimatorsEnabled()) {
            arrow.animate().rotation(if (open) 90f else 0f).setDuration(180).start()
        } else arrow.rotation = if (open) 90f else 0f
        ViewCompat.setStateDescription(this, if (open) tr("Развёрнуто") else tr("Свёрнуто"))
    }
}
