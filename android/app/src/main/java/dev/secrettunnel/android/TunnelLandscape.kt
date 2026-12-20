package dev.secrettunnel.android

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.os.PowerManager
import android.os.SystemClock
import android.view.View
import android.view.ViewTreeObserver
import android.widget.FrameLayout
import kotlin.math.PI
import kotlin.math.sin

/** The measured width determines the horizon. Text and controls never cover the artwork. */
internal class TunnelLandscape(context: Context, dark: Boolean) : FrameLayout(context) {
    private val light = LightLayer(context)
    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        setBackgroundResource(if (dark) R.drawable.tunnel_night else R.drawable.tunnel_day)
        addView(light, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        super.onMeasure(widthMeasureSpec, MeasureSpec.makeMeasureSpec(width * 164 / 400, MeasureSpec.EXACTLY))
    }

    fun show(state: TunnelLogo.State, rate: TrafficMeter.Rate) = light.show(state, rate)

    private class LightLayer(context: Context) : View(context) {
        private val glow = context.getDrawable(R.drawable.tunnel_light)!!.mutate()
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeCap = Paint.Cap.ROUND }
        private val power = context.getSystemService(PowerManager::class.java)
        private val bounds = Rect()
        private val onScroll = ViewTreeObserver.OnScrollChangedListener { checkVisibility() }
        private var visible = false
        private var ambient = false
        private var state = TunnelLogo.State.OFF
        private var receiving = false
        private var sending = false
        private var expires = 0L
        private var changedAt = 0L
        private var from = 0f
        private var brightness = 0f

        fun show(next: TunnelLogo.State, rate: TrafficMeter.Rate) {
            val still = !ValueAnimator.areAnimatorsEnabled() || power.isPowerSaveMode
            val down = next == TunnelLogo.State.ON && rate.down > 0
            val up = next == TunnelLogo.State.ON && rate.up > 0
            val now = SystemClock.elapsedRealtime()
            val expired = now >= expires
            if (down || up) expires = now + 1_600L
            if (!(expired && (down || up)) && state == next && down == receiving && up == sending && still == ambient) return
            if (state != next) {
                changedAt = now
                from = brightness
                state = next
            }
            ambient = still
            receiving = down
            sending = up
            invalidate()
        }

        override fun onAttachedToWindow() {
            super.onAttachedToWindow()
            viewTreeObserver.addOnScrollChangedListener(onScroll)
        }

        override fun onDetachedFromWindow() {
            viewTreeObserver.removeOnScrollChangedListener(onScroll)
            visible = false
            super.onDetachedFromWindow()
        }

        override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
            glow.setBounds(0, 0, w, h)
            checkVisibility()
        }

        override fun onVisibilityAggregated(isVisible: Boolean) {
            super.onVisibilityAggregated(isVisible)
            checkVisibility()
        }

        override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
            super.onWindowFocusChanged(hasWindowFocus)
            checkVisibility()
        }

        private fun checkVisibility() {
            val inFrame = hasWindowFocus() && windowVisibility == VISIBLE && isShown && getLocalVisibleRect(bounds)
            if (visible != inFrame) {
                visible = inFrame
                invalidate()
            }
        }

        override fun onDraw(canvas: Canvas) {
            val now = SystemClock.elapsedRealtime()
            val motion = visible && !ambient
            val seeking = state == TunnelLogo.State.CONNECTING
            val flowing = (receiving || sending) && now < expires
            val target = when (state) {
                TunnelLogo.State.OFF -> 0f
                TunnelLogo.State.CONNECTING -> if (motion) .55f + .29f * sin(now * PI / 900).toFloat() else .55f
                TunnelLogo.State.ON -> 1f
            }
            val fraction = if (motion) ((now - changedAt) / 360f).coerceIn(0f, 1f) else 1f
            brightness = from + (target - from) * fraction * (2 - fraction)
            if (brightness > 0) {
                glow.alpha = (brightness * 255).toInt().coerceIn(0, 255)
                glow.draw(canvas)
            }
            if (!motion) return
            if (flowing) {
                canvas.scale(width / 400f, height / 164f)
                val phase = now % 1_400L / 1_400f
                if (receiving) lane(canvas, -1, phase, 0xff8adfff.toInt())
                if (sending) lane(canvas, 1, 1f - (phase + .36f) % 1f, 0xffffbd5e.toInt())
            }
            if (seeking || flowing || fraction < 1f) postInvalidateDelayed(32)
        }

        private fun lane(canvas: Canvas, side: Int, phase: Float, color: Int) {
            val p = phase * phase
            val end = p + .12f + p * .15f
            val x = 200 + side * (5 + p * 109)
            val y = 116 + 48 * p
            val x2 = 200 + side * (5 + end * 109)
            val y2 = 116 + 48 * end
            val alpha = (255 * sin(PI * phase).coerceIn(0.0, 1.0)).toInt()
            val width = 1.5f + p * 2f
            paint.color = color
            paint.alpha = alpha / 4
            paint.strokeWidth = width * 2.8f
            canvas.drawLine(x, y, x2, y2, paint)
            paint.alpha = alpha
            paint.strokeWidth = width
            canvas.drawLine(x, y, x2, y2, paint)
            paint.color = android.graphics.Color.WHITE
            paint.alpha = alpha
            paint.strokeWidth = width * .44f
            canvas.drawLine(x, y, x2, y2, paint)
        }
    }
}
