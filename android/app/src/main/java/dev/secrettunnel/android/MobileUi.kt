package dev.secrettunnel.android

import android.content.Context
import android.content.res.Configuration
import android.graphics.*
import android.graphics.drawable.GradientDrawable
import android.view.View
import kotlin.math.max
import java.util.Locale

internal enum class Appearance(private val labelKey: String) {
    SYSTEM("Системная"),
    LIGHT("Светлая"),
    DARK("Тёмная");

    val label: String get() = tr(labelKey)

    fun isDark(configuration: Configuration): Boolean = when (this) {
        SYSTEM -> configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK ==
            Configuration.UI_MODE_NIGHT_YES
        LIGHT -> false
        DARK -> true
    }
}

internal enum class Accent(val labelKey: String) {
    BLUE("Синий"), GRAPHITE("Графитовый"), WARM("Тёплый");
    val label: String get() = tr(labelKey)
}

internal class Palette private constructor(
    val background: Int,
    val surface: Int,
    val raised: Int,
    val border: Int,
    val text: Int,
    val muted: Int,
    val accent: Int,
    val onAccent: Int,
    val upload: Int,
    val warning: Int,
    val error: Int,
) {
    fun panel(color:Int=surface,radius:Float=20f,stroke:Int=0)=GradientDrawable().apply {
        setColor(color);cornerRadius=radius
        if(stroke!=0) setStroke(1,stroke)
    }

    companion object {
        fun forContext(context: Context, dark: Boolean): Palette {
            val base = if (dark) this.dark else light
            val choice = Accent.entries.firstOrNull { it.name == context.getSharedPreferences("tunnel", Context.MODE_PRIVATE).getString("accent", null) } ?: Accent.BLUE
            val color = when(choice) {
                Accent.BLUE -> base.accent
                Accent.GRAPHITE -> if(dark) 0xffbdc4d0.toInt() else 0xff49515f.toInt()
                Accent.WARM -> if(dark) 0xffe2c29b.toInt() else 0xff875e31.toInt()
            }
            return Palette(base.background,base.surface,base.raised,base.border,base.text,base.muted,color,base.onAccent,base.upload,base.warning,base.error)
        }
        val light = Palette(
            background = 0xfff5f6f8.toInt(),
            surface = 0xffffffff.toInt(),
            raised = 0xffe9edf3.toInt(),
            border = 0xffd9dfe8.toInt(),
            text = 0xff202b3a.toInt(),
            muted = 0xff5f6c7e.toInt(),
            accent = 0xff48698f.toInt(),
            onAccent = 0xffffffff.toInt(),
            upload = 0xff543bb7.toInt(),
            warning = 0xff8a5300.toInt(),
            error = 0xffa42324.toInt(),
        )
        val dark = Palette(
            background = Color.rgb(20,26,35),
            surface = Color.rgb(28,37,50),
            raised = Color.rgb(39,51,69),
            border = Color.rgb(59,73,94),
            text = Color.rgb(229,234,242),
            muted = Color.rgb(166,180,199),
            accent = Color.rgb(169,191,221),
            onAccent = Color.rgb(20,26,35),
            upload = Color.rgb(173,183,255),
            warning = Color.rgb(255,205,126),
            error = Color.rgb(255,157,157),
        )
    }
}

class TrafficMeter {
    private var previousTime=0L
    private var previousRx=0L
    private var previousTx=0L
    data class Rate(val down:Double,val up:Double)
    fun sample(now:Long,rx:Long,tx:Long):Rate {
        val elapsed=now-previousTime
        val valid=previousTime!=0L&&elapsed in 100..5000&&rx>=previousRx&&tx>=previousTx
        val rate=if(valid) Rate((rx-previousRx)*1000.0/elapsed,(tx-previousTx)*1000.0/elapsed) else Rate(0.0,0.0)
        previousTime=now;previousRx=rx;previousTx=tx
        return rate
    }
    companion object {
        fun bytes(value:Double)=when {
            value>=1048576->String.format(Locale.US,"%.1f MiB",value/1048576)
            value>=1024->String.format(Locale.US,"%.1f KiB",value/1024)
            else->"${value.toLong().coerceAtLeast(0)} B"
        }
    }
}

internal class NetworkChart(context: Context, private val palette: Palette) : View(context) {
    private var window=TrafficWindow(0,0,emptyList())
    private val paint=Paint(Paint.ANTI_ALIAS_FLAG)
    fun show(history:TrafficWindow) {
        if(window==history)return
        window=history
        invalidate()
    }
    override fun onDraw(canvas:Canvas) {
        super.onDraw(canvas)
        val points=window.points
        val density=resources.displayMetrics.density
        val left=4*density;val right=width-4*density;val top=24*density;val bottom=height-22*density
        val peak=points.maxOfOrNull{max(it.rate.down,it.rate.up)}?.coerceAtLeast(1024.0)?:1024.0
        paint.style=Paint.Style.FILL;paint.textSize=10*density;paint.color=palette.muted
        canvas.drawText(TrafficMeter.bytes(peak)+tr("/с"),left,13*density,paint)
        paint.color=palette.border;paint.strokeWidth=density
        for(i in 0..2){val y=top+(bottom-top)*i/2;canvas.drawLine(left,y,right,y,paint)}
        fun line(down:Boolean,color:Int) {
            if(points.size<2)return
            val path=Path()
            val span=(window.end-window.start).coerceAtLeast(1)
            points.forEachIndexed{i,p->
                val x=left+((p.timeMillis-window.start).toFloat()/span).coerceIn(0f,1f)*(right-left)
                val y=(bottom-(if(down)p.rate.down else p.rate.up)/peak*(bottom-top)).toFloat()
                if(i==0)path.moveTo(x,y)else path.lineTo(x,y)
            }
            paint.color=color;paint.style=Paint.Style.STROKE;paint.strokeWidth=2*density
            paint.strokeJoin=Paint.Join.ROUND;canvas.drawPath(path,paint)
        }
        line(true,palette.accent);line(false,palette.upload)
        paint.style=Paint.Style.FILL;paint.textSize=10*density;paint.color=palette.muted
        if(points.isNotEmpty()) {
            val elapsed=(window.end-window.start)/1000
            val label=if(elapsed>=60) tr("−{0} мин {1} с", elapsed/60, elapsed%60) else tr("−{0} с", elapsed)
            canvas.drawText(label,left,height-3*density,paint)
            canvas.drawText(tr("Последний замер"),right-paint.measureText(tr("Последний замер")),height-3*density,paint)
        }
    }
}

class NavigationIcon(context:Context,private val kind:String,var tint:Int):View(context) {
    private val paint=Paint(Paint.ANTI_ALIAS_FLAG)
    override fun onDraw(canvas:Canvas) {
        super.onDraw(canvas);canvas.save();canvas.translate((width-height)/2f,0f);canvas.scale(height/24f,height/24f)
        paint.color=tint;paint.style=Paint.Style.STROKE;paint.strokeWidth=1.8f;paint.strokeCap=Paint.Cap.ROUND;paint.strokeJoin=Paint.Join.ROUND
        fun line(x:Float,y:Float,x2:Float,y2:Float)=canvas.drawLine(x,y,x2,y2,paint)
        when(kind) {
            "home","privacy"->{val p=Path();p.moveTo(12f,3f);p.lineTo(20f,6f);p.lineTo(19f,14f);p.quadTo(17f,19f,12f,22f);p.quadTo(7f,19f,5f,14f);p.lineTo(4f,6f);p.close();canvas.drawPath(p,paint);line(8f,12f,11f,15f);line(11f,15f,16f,9f)}
            "files"->{val p=Path().apply{moveTo(3f,7f);lineTo(3f,5f);lineTo(10f,5f);lineTo(12f,8f);lineTo(21f,8f);lineTo(21f,20f);lineTo(3f,20f);close()};canvas.drawPath(p,paint)}
            "servers"->{for(y in listOf(4f,13f)){canvas.drawRoundRect(4f,y,20f,y+7f,2f,2f,paint);line(8f,y+3.5f,8.1f,y+3.5f);line(13f,y+3.5f,17f,y+3.5f)}}
            "proxies"->{line(4f,8f,20f,8f);line(16f,4f,20f,8f);line(20f,8f,16f,12f);line(20f,17f,4f,17f);line(4f,17f,8f,13f);line(4f,17f,8f,21f)}
            "apps"->{for(x in listOf(4f,14f))for(y in listOf(4f,14f))canvas.drawRoundRect(x,y,x+6f,y+6f,1.5f,1.5f,paint)}
            "logs"->{canvas.drawRoundRect(4f,3f,20f,21f,2f,2f,paint);for(y in listOf(8f,12f,16f))line(8f,y,16f,y)}
            "speed"->{canvas.drawArc(3f,5f,21f,23f,180f,180f,false,paint);line(12f,14f,16.5f,9f);canvas.drawCircle(12f,14f,1.2f,paint)}
            "stats"->{line(4f,20f,20f,20f);for((x,top) in listOf(6.5f to 13f,11f to 7f,15.5f to 10f))canvas.drawRoundRect(x,top,x+3f,20f,1f,1f,paint)}
            "catalog"->{canvas.drawCircle(12f,12f,9f,paint);canvas.drawOval(8f,3f,16f,21f,paint);line(3f,12f,21f,12f)}
            "settings"->{
                for((y,knob) in listOf(6f to 9f,12f to 15f,18f to 10f)){
                    line(4f,y,knob-2f,y);line(knob+2f,y,20f,y);canvas.drawCircle(knob,y,2f,paint)
                }
            }
            "about"->{canvas.drawCircle(12f,12f,8.5f,paint);line(12f,12f,12f,16f);line(12f,8f,12f,8.1f)}
            "help"->{
                canvas.drawCircle(12f,12f,8.5f,paint)
                val mark=Path().apply{moveTo(9.5f,9.5f);cubicTo(9.5f,6f,15.5f,6.5f,14.5f,10f);cubicTo(14f,11.5f,12f,11.5f,12f,13.5f)}
                canvas.drawPath(mark,paint);line(12f,16.5f,12f,16.6f)
            }
            "more"->{paint.style=Paint.Style.FILL;for(x in listOf(6f,12f,18f))canvas.drawCircle(x,12f,1.7f,paint)}
        }
        canvas.restore()
    }
}
