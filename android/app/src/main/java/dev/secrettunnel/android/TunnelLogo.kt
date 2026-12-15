package dev.secrettunnel.android

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.*
import android.view.View
import android.view.animation.AccelerateDecelerateInterpolator

/** Same slate arches and warm exit as design/logo.svg; only the exit pulses. */
internal class TunnelLogo(context: Context) : View(context) {
    enum class State { OFF, CONNECTING, ON }
    private var state = State.OFF
    private var light = .3f
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val arches = listOf(Triple(104f,254f,30f),Triple(164f,278f,24f),Triple(211f,304f,18f))
    private val colors = listOf(0xff9fb6cc.toInt(),0xff7089a3.toInt(),0xff52647b.toInt())
    private val animation = ValueAnimator.ofFloat(.3f,1f).apply {
        duration=800;repeatCount=ValueAnimator.INFINITE;repeatMode=ValueAnimator.REVERSE
        interpolator=AccelerateDecelerateInterpolator()
        addUpdateListener { light=it.animatedValue as Float;invalidate() }
    }
    init { isFocusable=false;importantForAccessibility=IMPORTANT_FOR_ACCESSIBILITY_NO }
    fun show(next: State) { if(state==next)return;state=next;syncAnimation();invalidate() }
    private fun syncAnimation() {
        if(state==State.CONNECTING && isAttachedToWindow && isShown && windowVisibility==VISIBLE && ValueAnimator.areAnimatorsEnabled()) {
            if(!animation.isStarted)animation.start()
        } else { animation.cancel();light=.65f }
    }
    override fun onVisibilityAggregated(isVisible:Boolean) { super.onVisibilityAggregated(isVisible);syncAnimation() }
    override fun onDetachedFromWindow() { animation.cancel();super.onDetachedFromWindow() }
    override fun onDraw(canvas:Canvas) {
        super.onDraw(canvas)
        val size=minOf(width,height).toFloat();val save=canvas.save()
        canvas.translate((width-size)/2,(height-size)/2);canvas.scale(size/512f,size/512f)
        paint.style=Paint.Style.FILL;paint.color=0xff1c293b.toInt();paint.shader=null
        canvas.drawRoundRect(0f,0f,512f,512f,112f,112f,paint)
        arches.forEachIndexed { index,(left,spring,thickness) ->
            val right=512f-left;val radius=256f-left
            val path=Path().apply {moveTo(left,412f);lineTo(left,spring);arcTo(left,spring-radius,right,spring+radius,180f,180f,false);lineTo(right,412f)}
            paint.style=Paint.Style.STROKE;paint.strokeWidth=thickness;paint.color=colors[index]
            canvas.drawPath(path,paint)
        }
        val alpha=when(state){State.ON->1f;State.CONNECTING->light;State.OFF->0f}
        paint.style=Paint.Style.FILL
        if(alpha>0){
            paint.shader=RadialGradient(256f,332f,60f,intArrayOf((alpha*100).toInt().shl(24) or 0xffdc9b,0x00ffdc9b),null,Shader.TileMode.CLAMP)
            canvas.drawCircle(256f,332f,60f,paint);paint.shader=null
        }
        paint.color=if(state==State.OFF)0xff76879c.toInt() else ((alpha*255).toInt().shl(24) or 0xffe3ad)
        val exit=Path().apply {moveTo(240f,344f);lineTo(240f,322f);arcTo(240f,306f,272f,338f,180f,180f,false);lineTo(272f,344f);close()}
        canvas.drawPath(exit,paint);canvas.restoreToCount(save)
    }
}
