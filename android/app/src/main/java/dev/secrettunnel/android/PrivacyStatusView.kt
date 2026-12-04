package dev.secrettunnel.android

import android.content.Context
import android.graphics.Typeface
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

internal class PrivacyStatusView(context:Context,private val palette:Palette,onCheck:()->Unit,onConnections:()->Unit,onSettings:()->Unit):LinearLayout(context) {
    private val freshness=text("",12,palette.muted)
    private val cards=LinearLayout(context).apply{orientation=VERTICAL}
    private val rows=linkedMapOf<String,Triple<TextView,TextView,TextView>>()
    private val check=action(tr("Проверить соединение"),true,onCheck)
    init {
        orientation=VERTICAL
        addView(text(tr("Приватность"),24,palette.text,true))
        addView(text(tr("Что работает сейчас и что подтверждено проверками."),14,palette.muted),spacing(8))
        addView(check,spacing(16));addView(freshness,spacing(12));addView(cards)
        addView(text(tr("Пробы идут через SOCKS. Успешный ответ не доказывает отсутствие DNS/IP-утечек или захват выбранного приложения."),12,palette.muted),spacing(16))
        addView(action(tr("Наблюдаемые соединения"),false,onConnections),spacing(16))
        addView(action(tr("Настройки"),false,onSettings),spacing(12))
    }
    private fun dp(value:Int)=(value*resources.displayMetrics.density).toInt()
    private fun spacing(top:Int)=LayoutParams(-1,-2).apply{topMargin=dp(top)}
    private fun text(value:String,size:Int,color:Int,bold:Boolean=false)=TextView(context).apply {
        text=value;textSize=size.toFloat();setTextColor(color)
        if(bold)typeface=Typeface.create("sans-serif-medium",Typeface.NORMAL)
    }
    private fun action(title:String,primary:Boolean,run:()->Unit)=Button(context).apply {
        text=title;isAllCaps=false;minimumHeight=dp(48);setTextColor(if(primary)palette.onAccent else palette.accent)
        background=palette.panel(if(primary)palette.accent else palette.raised,dp(14).toFloat())
        setOnClickListener{run()}
    }
    private fun update(view:TextView,value:String){if(view.text.toString()!=value)view.text=value}
    fun show(snapshot:PrivacyStatus.Snapshot,sampleAge:Long) {
        update(freshness,if(snapshot.fresh)tr("Состояние обновлено {0} с назад",sampleAge.coerceAtLeast(0)/1000) else tr("Нет свежих данных от приложения"))
        freshness.setTextColor(if(snapshot.fresh)palette.muted else palette.warning)
        check.isEnabled=snapshot.connected&&!snapshot.checking
        check.alpha=if(check.isEnabled)1f else .45f
        update(check,if(snapshot.checking)tr("Проверяем…") else tr("Проверить соединение"))
        if(rows.keys.toList()!=snapshot.rows.map{it.id}) {
            cards.removeAllViews();rows.clear()
            snapshot.rows.forEach{row->
                val title=text(row.title,14,palette.muted,true)
                val value=text("",18,palette.text,true);val detail=text("",12,palette.muted)
                val card=LinearLayout(context).apply{
                    orientation=VERTICAL;setPadding(dp(20),dp(20),dp(20),dp(20));background=palette.panel(palette.surface,dp(16).toFloat())
                    addView(title);addView(value,spacing(8));addView(detail,spacing(8))
                }
                cards.addView(card,spacing(12));rows[row.id]=Triple(title,value,detail)
            }
        }
        snapshot.rows.forEach{row->rows[row.id]?.let{(title,value,detail)->
            update(title,row.title);update(value,row.value);update(detail,row.detail);detail.visibility=if(row.detail.isBlank())GONE else VISIBLE
            value.setTextColor(if(row.caution)palette.warning else palette.text)
        }}
    }
}
