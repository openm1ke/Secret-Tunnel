package dev.secrettunnel.android

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout

/** Both halves refer to the same artwork; the system choice follows the OS at runtime. */
private class ThemePreview(context: Context, private val theme: Appearance) : View(context) {
    private val day = context.getDrawable(R.drawable.tunnel_day)!!
    private val night = context.getDrawable(R.drawable.tunnel_night)!!

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        setMeasuredDimension(width, width * 164 / 400)
    }

    override fun onDraw(canvas: Canvas) {
        if (theme != Appearance.DARK) {
            day.setBounds(0,0,width,height)
            day.draw(canvas)
        }
        if (theme != Appearance.LIGHT) {
            if (theme == Appearance.SYSTEM) canvas.clipRect(width / 2,0,width,height)
            night.setBounds(0,0,width,height)
            night.draw(canvas)
        }
    }
}

internal fun PhoneUi.appearanceChoices(store: SettingsStore, changed: () -> Unit): LinearLayout {
    val stacked = context.resources.configuration.let { it.screenWidthDp / it.fontScale < 360 }
    val root = surface()
    root.setPadding(dp(12), dp(12), dp(12), dp(12))
    fun <T> options(
        entries: List<T>, value: T, label: (T) -> String, preview: (T) -> View, pick: (T) -> Unit,
    ) = LinearLayout(context).apply {
        orientation = if (stacked) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
        for ((i, choice) in entries.withIndex()) {
            val control = LinearLayout(context).apply {
                orientation = if (stacked) LinearLayout.HORIZONTAL else LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                isSelected = choice == value
                isFocusable = true
                minimumHeight = dp(48)
                contentDescription = label(choice)
                setPadding(dp(6),dp(7),dp(6),dp(7))
                val fill = if (isSelected) palette.raised else Color.TRANSPARENT
                background = palette.feedback(context, fill, 13, if (isSelected) palette.accent else 0)
                val image = preview(choice)
                val size = if (choice is Accent) dp(20) else -2
                val width = if (choice is Accent) size else if (stacked) dp(80) else -1
                addView(image, LinearLayout.LayoutParams(width, size))
                val caption = title(label(choice), 13, if (isSelected) palette.accent else palette.text, isSelected)
                if (stacked) addView(caption, LinearLayout.LayoutParams(0,-2,1f).apply { marginStart = dp(12) })
                else {
                    caption.gravity = Gravity.CENTER
                    addView(caption, space(6))
                }
                setOnClickListener {
                    if (choice != value) {
                        pick(choice)
                        changed()
                    }
                }
            }
            if (stacked) addView(control, space(3))
            else addView(control, LinearLayout.LayoutParams(0,-1,1f).apply { if (i > 0) marginStart = dp(4) })
        }
    }
    root.addView(title(tr("Тема"), 16))
    root.addView(options(Appearance.entries, store.appearance, { it.label }, {
        ThemePreview(context, it).apply {
            background = palette.panel(palette.raised, dp(8).toFloat())
            clipToOutline = true
        }
    }) { store.appearance = it }, space(10))
    root.addView(title(tr("Акцентный цвет"), 16), space(16))
    root.addView(options(Accent.entries, store.accent, { it.label }, { choice ->
        View(context).apply {
            background = palette.panel(Palette.accentColor(choice,palette.isDark), dp(10).toFloat())
        }
    }) { store.accent = it }, space(10))
    return root
}
