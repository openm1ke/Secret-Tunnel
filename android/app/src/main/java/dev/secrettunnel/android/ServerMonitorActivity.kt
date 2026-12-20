package dev.secrettunnel.android

import android.app.AlertDialog
import android.content.Context
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.View
import android.widget.*
import androidx.core.view.WindowCompat
import org.json.JSONObject

internal class ServerMonitorSession(context:Context) {
    val store=SettingsStore(context.applicationContext)
    var server=store.activeProxy?.serverId?:store.servers().firstOrNull()?.id.orEmpty()
    var snapshot:JSONObject?=null
    var error=""
    var busy=false
    var received=0L
    var changed:(()->Unit)?=null
    @Volatile private var request:String?=null
    fun cancel(){
        val token=request?:return
        request=null;busy=false
        Thread {runCatching {ServerApi(NativeBridge).cancel(token)}}.start()
    }
    fun refresh(includeUpdates:Boolean=false){
        if(busy||server.isEmpty())return
        busy=true;error=""
        val id=server
        val token=java.util.UUID.randomUUID().toString().replace("-","")
        request=token
        Thread {
            var data:JSONObject?=null;var fault=""
            try {
                NativeBridge.requireAvailable()
                data=store.withSshConfig(store.route(id)){check(request==token);ServerApi(NativeBridge).inspect(it.toString(),token,includeUpdates).json()}
            } catch(e:Exception) {data=null;fault=ConnectionMessages.describe(e.message.orEmpty())}
            Handler(Looper.getMainLooper()).post {
                if(request!=token)return@post
                request=null
                if(server==id){
                    data?.let{fresh->if(fresh.optJSONObject("updates")?.optString("status")=="not_requested"){
                        snapshot?.optJSONObject("updates")?.let{fresh.put("updates",it)}
                    }}
                    snapshot=data;error=fault;received=if(data==null)0 else SystemClock.elapsedRealtime()
                }
                busy=false;changed?.invoke()
            }
        }.start()
    }
}

class ServerMonitorActivity:LocalizedActivity(){
    private lateinit var session:ServerMonitorSession
    private lateinit var palette:Palette
    private lateinit var body:LinearLayout
    private lateinit var scroll:ScrollView
    private val handler=Handler(Looper.getMainLooper())
    private val tick=object:Runnable {override fun run(){render();handler.postDelayed(this,30_000)}}
    private val phone by lazy { PhoneUi(this,palette) }
    private val tv by lazy { isTunnelTelevision() }
    private fun dp(v:Int)=(v*resources.displayMetrics.density).toInt()
    override fun onCreate(state:Bundle?){
        val dark=SettingsStore(this).appearance.isDark(resources.configuration)
        setTheme(if(dark)R.style.Theme_SecretTunnel_Dark else R.style.Theme_SecretTunnel_Light)
        super.onCreate(state);palette=Palette.forContext(this,dark)
        session=lastNonConfigurationInstance as? ServerMonitorSession?:ServerMonitorSession(applicationContext)
        window.statusBarColor=palette.background;window.navigationBarColor=palette.background
        WindowCompat.getInsetsController(window,window.decorView).apply{isAppearanceLightStatusBars=!dark;isAppearanceLightNavigationBars=!dark}
        session.changed={if(!isFinishing&&!isDestroyed)render()}
        render()
    }
    override fun onRetainNonConfigurationInstance():Any=session
    override fun onResume(){super.onResume();handler.postDelayed(tick,30_000);render()}
    override fun onPause(){handler.removeCallbacks(tick);super.onPause()}
    override fun onDestroy(){session.changed=null;if(isFinishing)session.cancel();super.onDestroy()}
    private fun text(value:String,size:Float=15f)=TextView(this).apply{text=value;textSize=size;setTextColor(palette.text);setPadding(dp(4),dp(8),dp(4),dp(8));setTextIsSelectable(true)}
    private fun button(value:String,action:()->Unit)=Button(this).apply{
        text=value;isAllCaps=false;minHeight=dp(48);isEnabled=!session.busy;setTextColor(palette.accent)
        background=android.graphics.drawable.GradientDrawable().apply{setColor(palette.raised);cornerRadius=dp(14).toFloat();setStroke(dp(1),palette.border)}
        if (!tv) {
            phone.style(this, value == tr("Обновить состояние"))
            if (!isEnabled) alpha = .5f
        }
        setOnClickListener{action()}
    }
    private fun add(view:View){body.addView(view,LinearLayout.LayoutParams(-1,-2).apply{bottomMargin=dp(8)})}
    private fun bytes(value:JSONObject,key:String)=if(value.isNull(key))tr("Нет данных") else android.text.format.Formatter.formatShortFileSize(this,value.optLong(key))
    private fun state(value:String)=tr(when(value){"active"->"Работает";"inactive"->"Остановлена";"failed"->"Ошибка службы";"not_installed"->"Не установлена";"activating"->"Запускается";"deactivating"->"Останавливается";else->"Проверка недоступна"})
    private fun render(){
        val position=if(::scroll.isInitialized)scroll.scrollY else 0
        body=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL;setPadding(dp(20),dp(18),dp(20),dp(28));setBackgroundColor(palette.background)}
        scroll=ScrollView(this).apply{addView(body)};setContentView(scroll)
        if (tv) {
            add(button("‹ "+tr("Ещё")){finish()}.apply{isEnabled=true;background=null})
            add(text(tr("Монитор сервера"),25f))
        } else {
            val inset = dp(maxOf(16,(resources.configuration.screenWidthDp-580)/2))
            body.setPadding(inset,dp(8),inset,dp(24))
            add(LinearLayout(this).apply {
                gravity = android.view.Gravity.CENTER_VERTICAL
                addView(phone.iconButton("back",tr("Назад")) { finish() })
                addView(phone.title(tr("Монитор сервера"),23), LinearLayout.LayoutParams(0,-2,1f))
            })
        }
        val profiles=session.store.servers()
        if(profiles.isEmpty()){add(text(tr("Добавьте сервер в разделе «Серверы».")));return}
        add(Spinner(this).apply{
            adapter=ArrayAdapter(this@ServerMonitorActivity,android.R.layout.simple_spinner_dropdown_item,profiles.map{it.name})
            isEnabled=!session.busy;contentDescription=tr("Сервер");minimumHeight=dp(48)
            setSelection(profiles.indexOfFirst{it.id==session.server}.coerceAtLeast(0))
            onItemSelectedListener=object:AdapterView.OnItemSelectedListener {
                override fun onNothingSelected(parent:AdapterView<*>?) {}
                override fun onItemSelected(parent:AdapterView<*>?,view:View?,n:Int,id:Long){
                    if(session.server!=profiles[n].id){session.cancel();session.server=profiles[n].id;session.snapshot=null;session.error="";render()}
                }
            }
        })
        add(button(if(session.busy)tr("Получаем состояние…")else tr("Обновить состояние")){session.refresh();render()})
        add(text(tr("Только чтение. Не меняем настройки, не используем sudo и не обновляем пакеты."),13f))
        if(session.error.isNotEmpty()){
            add(text(session.error))
            add(button(tr("Проверить ключи SSH")){
                val endpoints=runCatching{session.store.route(session.server)}.getOrElse{return@button}
                AlertDialog.Builder(this).setTitle(tr("Ключи SSH")).setItems(endpoints.map{it.profile.name}.toTypedArray()){_,n->
                    KeyUnlockDialog.show(this,this,SettingsStore(this,endpoints[n].profile.id))
                }.show()
            })
        }
        val s=session.snapshot
        if(s==null){if(!session.busy&&session.error.isEmpty())add(text(tr("Выберите сервер и обновите состояние. Активный туннель не требуется.")));return}
        val age=(SystemClock.elapsedRealtime()-session.received)/1000
        add(text(if(age>75)tr("Снимок устарел")else tr("Снимок получен"),19f))
        add(text(tr("Получен {0} с назад",age)+" · "+tr("Запрос через SSH: {0} мс",s.optLong("request_ms")),13f))
        if(!s.isNull("os"))add(text(s.optString("os")))
        fun metric(title: String,value: String) {
            if (tv) { add(text(title,14f));add(text(value,23f));return }
            add(phone.surface().apply {
                setPadding(dp(16),dp(14),dp(16),dp(14))
                addView(phone.title(title,14,palette.muted,false))
                addView(phone.title(value,22).apply { fontFeatureSettings = "tnum" },phone.space(5))
            })
        }
        metric(tr("Загрузка CPU"),if(s.isNull("cpu_percent"))tr("Нет данных") else "%.1f%%".format(s.optDouble("cpu_percent")))
        metric(tr("Свободная память"),bytes(s,"memory_available")+" / "+bytes(s,"memory_total"))
        val disks=s.optJSONArray("disks")
        if(disks!=null)for(i in 0 until disks.length()){
            val d=disks.getJSONObject(i)
            metric(if(d.optString("scope")=="root")tr("Свободно на системном диске")else tr("Свободно в домашнем каталоге"),bytes(d,"free_bytes")+" / "+bytes(d,"total_bytes"))
        }
        metric(tr("Сеть сервера сейчас"),"↓ "+bytes(s,"rx_bytes_per_second")+"/"+tr("с")+" · ↑ "+bytes(s,"tx_bytes_per_second")+"/"+tr("с"))
        add(text(tr("Службы сервера"),20f))
        add(text("SSH · "+state(s.optString("ssh"))+"\nfail2ban · "+state(s.optString("fail2ban"))))
        add(text(if(s.isNull("agent_version"))tr("Версия агента недоступна")else tr("Агент {0}",s.optString("agent_version"))))
        add(text(tr("Блокировки в jail sshd")+" · "+if(s.isNull("banned"))tr("Счётчик недоступен")else s.optLong("banned")))
        add(text(tr("Работающая служба не подтверждает безопасность её настроек. Счётчик fail2ban может требовать дополнительных прав."),13f))
        add(text(tr("Обновления из кэша VPS"),20f))
        add(button(tr("Проверить локальный кэш обновлений")){session.refresh(true);render()})
        add(text(tr("Эта проверка тяжелее сбора ресурсов и запускается только вручную. Индекс из сети не обновляется."),13f))
        val updates=s.getJSONObject("updates")
        add(text(when(updates.optString("status")){
            "cached"->tr("Доступно пакетов: {0} · С пометкой security: {1}",updates.optLong("available"),updates.optLong("security"))
            "not_requested"->tr("Кэш обновлений ещё не проверялся.")
            else->tr("Кэш обновлений недоступен. Поддерживается локальный индекс APT.")
        }))
        add(text(tr("Возраст кэша надо учитывать. Ноль пакетов не подтверждает отсутствие уязвимостей."),13f))
        if(!updates.isNull("cache_at"))add(text(tr("Самый старый индекс: {0}",java.text.DateFormat.getDateTimeInstance().format(java.util.Date(updates.optLong("cache_at")*1000))),13f))
        if(!updates.isNull("checked_at"))add(text(tr("Проверка кэша: {0}",java.text.DateFormat.getDateTimeInstance().format(java.util.Date(updates.optLong("checked_at")*1000))),13f))
        add(text(tr("Время запроса включает SSH-вход и сбор счётчиков, это не ping."),13f))
        add(text(tr("Счётчики относятся к ресурсам, видимым серверу. Лимиты контейнера могут отличаться."),13f))
        add(text(tr("Сеть — сумма интерфейсов без loopback, не тест пропускной способности. Виртуальные интерфейсы могут учитывать один поток повторно."),13f))
        scroll.post{scroll.scrollTo(0,position)}
    }
}

