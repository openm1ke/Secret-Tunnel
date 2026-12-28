package dev.secrettunnel.android

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.ActivityNotFoundException
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Typeface
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.widget.*
import androidx.core.content.FileProvider
import androidx.core.view.WindowCompat
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.integration.android.IntentIntegrator
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import com.journeyapps.barcodescanner.BarcodeEncoder
import org.json.JSONObject
import java.io.File

internal const val MAX_TRANSFER_BYTES = 1_048_576
internal class ProfileTransferSession(private val context: Context) {
    var devices: DeviceAccessSession? = null
    fun manage(op: String) = work {
        val state = requireNotNull(devices)
        val awaiting = state.invitation?.getJSONObject("device")?.getString("id")
        try {
            val result = state.request(context, op)
            if(op=="list" && awaiting==null){
                val added=state.newActivations(result)
                if(added.isNotEmpty()) notice=tr("Новые устройства · {0}",added.joinToString(", "))
            }
            state.adding=false
            state.registry = null
            if (op == "invite") {
                state.invitation = result
                state.role="guest"; state.name = ""; state.files = false; state.tunnel = true
                qr = runCatching { BarcodeEncoder().encodeBitmap(result.getString("link"),BarcodeFormat.QR_CODE,800,800,
                    mapOf(EncodeHintType.ERROR_CORRECTION to ErrorCorrectionLevel.M,EncodeHintType.MARGIN to 4)) }.getOrNull()
            } else if (op != "list") {
                state.invitation = null
                qr = null
                notice = if(op=="limit") tr("Права ограничены") else if(op=="change") {
                    if(state.confirmation?.optJSONObject("policy")?.optBoolean("paused")==true) tr("Доступ возобновлён") else tr("Доступ приостановлен")
                } else if (state.confirmation?.isNull("expires")==true) tr("Доступ отозван") else tr("Приглашение отменено")
                state.registry = state.request(context, "list")
            } else {
                if (awaiting != null) {
                    val rows = result.getJSONArray("devices")
                    val match = (0 until rows.length()).map { rows.getJSONObject(it) }
                        .find { it.getString("id") == awaiting }
                    if (match != null && !match.isNull("expires") && result.getBoolean("owner")
                        && match.getLong("expires") * 1000 > System.currentTimeMillis()) {
                        notice = tr("Устройство ещё не приняло приглашение. QR-код и ссылка по-прежнему действуют.")
                        return@work
                    }
                    state.invitation = null
                    qr = null
                    notice = when {
                        match == null -> tr("Приглашение больше не найдено на сервере.")
                        match.isNull("expires") -> tr("Доступ выдан")
                        else -> tr("Срок истёк")
                    }
                }
                state.registry = result
            }
            state.role="guest"
        } catch(e:Exception) {
            state.adding=false
            state.registry=null
            throw e
        } finally { state.confirmation = null; state.operation="revoke" }
    }

    var receivedFromTvPairing=false
    fun leavePreview(){
        preview=null
        if(receivedFromTvPairing){
            payload=""
            code=""
            receivedFromTvPairing=false
        }
    }
    var invitationOnly=false
    var exportIds:List<String>?=null
    var payload=""
    var code=""
    var preview:JSONObject?=null
    var exported:JSONObject?=null
    var qr:Bitmap?=null
    var done=false
    var filesOnly=false
    var needsPassphrase=false
    var error=""
    var notice=""
    @Volatile var busy=false
        private set
    var changed:(()->Unit)?=null
    private val main=Handler(Looper.getMainLooper())
    private fun notifyChange(){main.post{changed?.invoke()}}
    fun work(action:()->Unit){
        if(busy)return
        busy=true;error="";notice="";notifyChange()
        Thread{
            try{NativeBridge.requireAvailable();action()}
            catch(error:Exception){this.error=error.message?:tr("Не удалось перенести серверы")}
            finally{busy=false;notifyChange()}
        }.start()
    }
    private fun response(raw:String)=JSONObject(raw).also{require(!it.has("error")){it.optString("error")}}
    fun prepareExport(ids:List<String>)=work{
        val document=SettingsStore(context).transferDocument(ids)
        val result=response(NativeBridge.transferExport(document.toString()))
        qr=if(result.optBoolean("qr_available"))BarcodeEncoder().encodeBitmap(result.getString("link"),BarcodeFormat.QR_CODE,800,800,
            mapOf(EncodeHintType.ERROR_CORRECTION to ErrorCorrectionLevel.M,EncodeHintType.MARGIN to 4))else null
        exported=result
    }
    fun unlock()=work{
        val value = response(NativeBridge.transferUnlock(payload,code,true))
        require(!invitationOnly || value.optJSONObject("invitation") != null) { tr("Откройте приглашение из «Мои устройства». Обычный профиль содержит копию ключа владельца.") }
        preview = value
    }
    fun importProfiles()=work{
        require(!TunnelVpnService.active){tr("Сначала остановите туннель")}
        val confirmed = requireNotNull(preview)
        val document=response(NativeBridge.transferUnlock(payload,code,false,context.noBackupFilesDir.absolutePath))
        val tunnel = confirmed.optJSONObject("invitation")?.getBoolean("tunnel") ?: true
        SettingsStore(context).importTransferred(document,createProxy=tunnel)
        filesOnly = !tunnel
        needsPassphrase=preview?.optJSONArray("servers")?.let { servers -> (0 until servers.length()).any { servers.getJSONObject(it).optBoolean("key_encrypted") } }==true
        payload="";code="";preview=null;done=true
    }
    fun clear(){devices=null;payload="";code="";exported=null;preview=null;qr=null}
}

open class ProfileTransferActivity:LocalizedActivity(){
    private lateinit var session:ProfileTransferSession
    private lateinit var palette:Palette
    private lateinit var body:LinearLayout
    private val tv get()=BuildConfig.FLAVOR=="tv" || resources.configuration.uiMode and Configuration.UI_MODE_TYPE_MASK == Configuration.UI_MODE_TYPE_TELEVISION
    private var showCode=false
    private var scanningTv=false
    private var receiver:java.net.ServerSocket?=null
    private var tvCode:Bitmap?=null

    private fun stopReceiver() {
        val server=receiver
        receiver=null
        tvCode=null
        server?.close()
    }
    override fun onStop() {
        if(receiver!=null) {
            stopReceiver()
            render()
        }
        super.onStop()
    }

    private fun transferError() = tr("Не удалось передать приглашение. Проверьте домашнюю сеть и откройте новый QR-код на телевизоре. Можно также использовать файл.")

    private fun receiveFromPhone() {
        val server=java.net.ServerSocket()
        receiver=server
        render()
        Thread {
            try {
                server.bind(java.net.InetSocketAddress(TvPairing.localAddress(),0),2)
                val (link,code)=TvPairing.receive(server) { token ->
                    val bitmap=BarcodeEncoder().encodeBitmap(token,BarcodeFormat.QR_CODE,600,600)
                    runOnUiThread { if(receiver===server){tvCode=bitmap;render()} }
                }
                runOnUiThread {
                    if(receiver===server) {
                        stopReceiver()
                        session.receivedFromTvPairing=true
                        session.payload=link
                        session.code=code
                        session.unlock()
                    }
                }
            } catch (_:Exception) {
                runOnUiThread { if(receiver===server){stopReceiver();session.error=transferError();render()} }
            } finally { server.close() }
        }.start()
    }
    private val density get()=resources.displayMetrics.density
    private fun dp(value:Int)=(value*density).toInt()
    override fun onCreate(state:Bundle?){
        val dark=SettingsStore(this).appearance.isDark(resources.configuration)
        setTheme(if(dark)R.style.Theme_SecretTunnel_Dark else R.style.Theme_SecretTunnel_Light)
        super.onCreate(state)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        palette=Palette.forContext(this,dark)
        window.statusBarColor=palette.background;window.navigationBarColor=palette.background
        WindowCompat.getInsetsController(window,window.decorView).apply{isAppearanceLightStatusBars=!dark;isAppearanceLightNavigationBars=!dark}
        session=lastNonConfigurationInstance as? ProfileTransferSession ?: ProfileTransferSession(applicationContext).also{model->
            if(this is DeviceAccessActivity) model.devices=DeviceAccessSession()
            else if(intent.action==Intent.ACTION_VIEW){model.payload=intent.dataString.orEmpty().take(MAX_TRANSFER_BYTES+1)}
            else model.exportIds=intent.getStringArrayListExtra("server_ids")?.toList()
        }
        session.changed={if(!isFinishing&&!isDestroyed)render()};render()
    }
    @Deprecated("Retained transfer session") override fun onRetainNonConfigurationInstance():Any=session
    override fun onDestroy(){timer.removeCallbacks(expireInvitation);session.changed=null;if(isFinishing)session.clear();super.onDestroy()}
    @Deprecated("Platform back")
    override fun onBackPressed() {
        if (session.busy) return
        if (receiver != null) { stopReceiver(); render(); return }
        val state = session.devices
        when {
            showCode -> showCode = false
            state?.confirmation != null -> state.confirmation = null
            session.preview != null -> session.leavePreview()
            state?.invitation != null -> {
                // Back must not inadvertently cancel or discard a live invitation.
                android.app.AlertDialog.Builder(this)
                    .setMessage(tr("Сохраните его отдельно от ссылки или файла. После закрытия окна код этого переноса нельзя восстановить."))
                    .setNegativeButton(tr("Назад"), null)
                    .setPositiveButton(tr("Закрыть")) { _, _ -> finish() }
                    .show()
                return
            }
            !state?.editingGroup.isNullOrEmpty() -> state?.editingGroup=""
            !state?.expandedGroup.isNullOrEmpty() -> state?.expandedGroup=""
            state?.center != null -> state.center=null
            state?.adding == true -> state.adding=false
            state?.expanded?.isNotEmpty()==true -> state.expanded=""
            state != null && state.serverId.isNotEmpty() -> session.devices = DeviceAccessSession()
            else -> { finish(); return }
        }
        session.notice = ""
        session.error = ""
        render()
    }

    private val focusMemory = FocusMemory()
    private var previousPage: ScrollView? = null
    private fun render(){
        previousPage?.let { focusMemory.remember("transfer", it, it) }
        val scroll=ScrollView(this).apply{isFillViewport=true;setBackgroundColor(palette.background)}
        body=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL;setPadding(dp(20),dp(24),dp(20),dp(24))}
        val frame=FrameLayout(this);frame.addView(body,FrameLayout.LayoutParams(if(tv)dp(minOf(640,resources.configuration.screenWidthDp))else -1,-2,Gravity.TOP or Gravity.CENTER_HORIZONTAL));scroll.addView(frame)
        setContentView(scroll)
        timer.removeCallbacks(expireInvitation)
        if(receiver!=null) {
            text(tr("На телефоне откройте приглашение и нажмите «Отправить на телевизор». Сканируйте этот QR-код в течение двух минут. Оба устройства должны быть в одной домашней сети."),14,false,palette.muted)
            tvCode?.let { bitmap ->
                val side = (resources.configuration.screenHeightDp - 175).coerceIn(140,320)
                body.addView(ImageView(this).apply {
                    setImageBitmap(bitmap)
                    contentDescription=tr("Ожидаем телефон…")
                }, LinearLayout.LayoutParams(-1,dp(side)))
            }
            button(tr("Назад")) { stopReceiver();render() }
            return
        }
        if (!session.busy && session.devices != null) {
            if (session.error.isNotEmpty()) text(tr(session.error),14,false,palette.error)
            if (session.notice.isNotEmpty()) text(tr(session.notice),14,false,palette.muted)
        }
        text(if(session.devices?.adding==true)tr("Добавить устройство") else if(session.devices!=null)tr("Мои устройства") else if(session.invitationOnly)tr("Принять приглашение") else if(session.exportIds==null)tr("Импортировать серверы") else tr("Поделиться серверами"),24,true)
        val devices=session.devices
        if(devices!=null) devicesUi(devices) else if(session.exportIds!=null)exportUi()else importUi()
        if(session.busy){body.addView(ProgressBar(this));text(tr("Обрабатываем настройки…"))}
        if(session.devices==null && session.error.isNotEmpty())text(tr(session.error),14,false,palette.error)
        if(session.devices==null && session.notice.isNotEmpty())text(tr(session.notice),14,false,palette.muted)
        if(devices?.adding!=true) button(tr("Закрыть")){finish()}
        previousPage = scroll
        if (!scroll.isInTouchMode) focusMemory.restore("transfer", scroll, scroll)
    }
    private val expireInvitation = Runnable {
        session.devices?.confirmation = null
        session.devices?.invitation = null
        session.qr = null
        showCode = false
        session.notice = tr("Срок приглашения истёк. Обновите список устройств.")
        render()
    }
    private val timer = Handler(Looper.getMainLooper())

    private fun deviceCenter(state: DeviceAccessSession, center: DeviceCenter) {
        val prefs = SettingsStore(this).prefs
        fun alias(id:String) = prefs.getString("device-card.$id","").orEmpty()
        val groups=center.cards(::alias)
        if (state.editingGroup.isNotEmpty()) {
            val id=state.editingGroup
            text(tr("Объединить доступы"),18,true)
            text(tr("Задайте одинаковое имя карточки для доступов одного устройства. Группировка хранится только здесь и не меняет права."))
            field(tr("Имя карточки"), state.groupName, 2150, true) { state.groupName=it }
            fun finish(value:String) {
                val editor=prefs.edit()
                if(value.isEmpty()) editor.remove("device-card.$id") else editor.putString("device-card.$id",value)
                editor.apply()
                state.editingGroup=""
                state.expandedGroup=if(value.isEmpty()) "id:$id" else "alias:$value"
                render()
            }
            for(existing in groups.keys.filter { it.startsWith("alias:") }.map { it.removePrefix("alias:") }.filter { it!=alias(id) }) {
                button(tr("В карточку · {0}",existing)) { finish(existing) }
            }
            button(tr("Сохранить"),true) {
                if(validDeviceName(state.groupName)) finish(state.groupName.trim())
                else Toast.makeText(this,tr("Укажите имя до 40 символов и выберите права доступа."),Toast.LENGTH_SHORT).show()
            }
            if(alias(id).isNotEmpty()) button(tr("Отделить доступ")) { finish("") }
            button(tr("Назад")) { state.editingGroup="";render() }
            return
        }
        button(tr("По серверам")) { state.center=null;state.expandedGroup="";render() }
        text(tr("Показаны управляемые доступы. Статус на момент обновления."),14,false,palette.muted)
        center.unavailable.forEach { text(tr("Не удалось проверить · {0}",it)) }
        if(center.accesses.isEmpty() && center.unavailable.isEmpty()) text(tr("Приглашённых устройств пока нет."))
        for((group,rows) in groups) {
            val main=rows.firstOrNull { !it.relay } ?: rows.first()
            val title=alias(main.id).ifEmpty { main.name }
            val open=state.expandedGroup==group
            button(title+"  ·  "+tr("Доступов · {0}",rows.distinctBy { it.id }.size)+"  "+if(open)"−" else "+") {
                state.expandedGroup=if(open)"" else group
                render()
            }
            if(!open)continue
            for((id,entries) in rows.groupBy { it.id }) {
                val row=entries.firstOrNull { !it.relay } ?: entries.first()
                text(row.name+" · "+id.take(8),16,true)
                if(row.hardware.isNotBlank())text(row.hardware,14,false,palette.muted)
                for(item in entries) {
                    text(item.route,15,true)
                    text(item.rights+" · "+item.status,14,false,palette.accent)
                    button(tr("Управлять доступом")) {
                        state.center=null
                        state.expandedGroup=""
                        state.serverId=item.profile
                        state.expanded=id
                        session.manage("list")
                    }
                }
                if (!group.startsWith("installation:")) button(tr("Объединить доступы")) {
                    state.editingGroup=id
                    state.groupName=alias(id)
                    render()
                }
            }
        }
    }

    private fun devicesUi(state: DeviceAccessSession) {
        if (session.busy) return
        if (DeviceKeyVault(this).locked) {
            text(tr("Сначала подтвердите доступ к SSH-ключам отпечатком или кодом устройства."))
            button(tr("Подтвердить доступ к сохранённым фразам"),true) {
                startActivityForResult(Intent(this,AppUnlockActivity::class.java).putExtra("mode","keys"),205)
            }
            return
        }
        if (state.serverId.isEmpty()) {
            text(tr("Выдайте каждому устройству отдельный ключ. Потеряли устройство? Отзовите его доступ и пригласите новое."))
            button(tr("Принять приглашение"),true) { session.devices = null; session.invitationOnly=true; render() }
            val profiles = SettingsStore(this).servers().filter { it.host.isNotBlank() }
            if (profiles.isEmpty()) text(tr("Для управления устройствами выберите прямой профиль сервера."))
            else {
                button(if(state.center==null)tr("Все устройства") else tr("Обновить список"),true) {
                    session.work { state.center = DeviceCenter.load(this) }
                }
                state.center?.let { center ->
                    deviceCenter(state,center)
                    return
                }
                text(tr("Показать устройства"),18,true)
            }
            for (profile in profiles) {
                val scoped = SettingsStore(this,profile.id)
                val hint = when {
                    !scoped.hasKey() -> tr("Добавьте SSH-ключ")
                    !isTrustedSshPin(scoped.fingerprint) -> tr("Сервер ещё не проверен")
                    else -> tr("Ключ и отпечаток сохранены")
                }
                val route = if (profile.jumpServerId == null) profile.name else runCatching {
                    resolveServerRoute(profile.id, profiles).joinToString(" → ") { it.name }
                }.getOrDefault(profile.name)
                button(route + " · " + hint) { state.serverId = profile.id; session.manage("list") }
            }
            text(tr("Импорт профиля копирует ключ. Отзыв общего ключа затронет все его копии."),14,false,palette.muted)
            return
        }
        SettingsStore(this).server(state.serverId)?.name?.let { text(it,16,true,palette.accent) }
        state.invitation?.let { invite ->
            val device = invite.getJSONObject("device")
            val access = device.getJSONObject("access")
            val time = device.getLong("expires") * 1000 - System.currentTimeMillis()
            timer.postDelayed(expireInvitation,time.coerceIn(0L,600000L))
            if (time <= 0L) return
            if (state.confirmation != null) {
                text(access.getString("name"),16,true)
                text(tr("Отменить приглашение? Использовать его больше не получится."))
                button(tr("Назад")) { state.confirmation=null; render() }
                button(tr("Подтвердить")) { session.manage("revoke") }
                return
            }
            text(tr("Действует до {0}", android.text.format.DateFormat.getTimeFormat(this).format(java.util.Date(device.getLong("expires") * 1000))))
            text(access.getString("name") + " · " + deviceRights(access),16,true)
            device.optJSONObject("policy")?.let { text(deviceRole(it.getString("role")),16,true) }
            text(tr("Одно приглашение на 10 минут. На новом устройстве откройте «Мои устройства» → «Принять приглашение». Код передайте отдельно."))
            if (showCode) {
                text(invite.getString("code"),20,true).apply { typeface=Typeface.MONOSPACE; isSaveEnabled=false }
            } else {
                if(!tv && packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)){
                    text(tr("На телевизоре откройте «Принять приглашение» → «Подключить с телефона»."),14,false,palette.muted)
                    button(tr("Отправить на телевизор"),true){
                        scanningTv=true
                        IntentIntegrator(this).setDesiredBarcodeFormats(IntentIntegrator.QR_CODE)
                            .setPrompt(tr("Сканируйте код только с экрана своего телевизора"))
                            .setBeepEnabled(false).setOrientationLocked(false).initiateScan()
                    }
                }
                session.qr?.let { bitmap ->
                    body.addView(ImageView(this).apply {
                        setImageBitmap(bitmap); contentDescription=tr("Сканировать QR-код")
                    },LinearLayout.LayoutParams(-1,dp(300)).apply { topMargin=dp(12) })
                }
                text(tr("На телевизоре откройте «Принять приглашение» → «Открыть файл». Перенесите файл на флешке и введите код отдельно."),14,false,palette.muted)
                button(tr("Поделиться ссылкой")) {
                    val send = Intent(Intent.ACTION_SEND).setType("text/plain")
                        .putExtra(Intent.EXTRA_TEXT,invite.getString("link"))
                    startActivity(Intent.createChooser(send,tr("Передать зашифрованные настройки")))
                }
                button(tr("Скопировать ссылку")) { copy(invite.getString("link"),tr("Ссылка переноса")) }
                button(tr("Сохранить файл")) {
                    startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).setType("application/octet-stream")
                        .addCategory(Intent.CATEGORY_OPENABLE).putExtra(Intent.EXTRA_TITLE,"SecretTunnel-device.stprofile"),203)
                }
            }
            button(if(showCode)tr("Скрыть код") else tr("Показать код")) { showCode=!showCode;render() }
            button(tr("Обновить список"),true) { showCode=false;session.manage("list") }
            button(tr("Отменить приглашение")) { showCode=false; state.confirmation=device; render() }
            return
        }
        state.confirmation?.let { row ->
            text(row.getJSONObject("access").getString("name")+" · "+row.getString("id").take(8),16,true)
            val affected=state.registry?.optJSONObject("dashboard")?.optJSONObject("states")?.optJSONObject(row.getString("id"))?.optInt("affected") ?: 0
            if (affected>0) text(tr("Устройства, которые перейдут владельцу: {0}. Их доступ сохранится.",affected))
            if(state.operation=="limit") {
                text(if(state.keepTunnel)tr("Оставить только туннель? Проверьте резервную копию ключа файлов.") else tr("Оставить только файлы?"))
                text(tr("Текущие сеансы завершатся. Для расширения прав понадобится новое приглашение."))
            } else if(state.operation=="change") {
                text(if(row.optJSONObject("policy")?.optBoolean("paused")==true) tr("Возобновить доступ с прежним ключом?")
                    else tr("Приостановить доступ? Сеансы завершатся. Ключ можно будет включить снова."))
            } else {
                text(if(row.isNull("expires")) tr("Отозвать доступ? Сеансы этого ключа завершатся. Для повторного подключения понадобится новое приглашение.")
                    else tr("Отменить приглашение? Использовать его больше не получится."))
                if(row.isNull("expires") && row.getJSONObject("access").getBoolean("files")) {
                    text(tr("Перед отзывом проверьте резервную копию ключа файлов. Если этот ключ был единственным, зашифрованные файлы станут недоступны."))
                }
            }
            button(tr("Назад")) { state.confirmation=null; render() }
            button(tr("Подтвердить")) { session.manage(state.operation) }
            return
        }
        if(!state.adding){
            if(state.registry?.optBoolean("owner")==true && state.registry?.has("invitation_block")==false){
                button(tr("Добавить устройство"),true){ state.beginInvitation();session.notice="";session.error="";render() }
            }
            button(tr("Обновить список")) { session.manage("list") }
            button(tr("Назад")) { session.devices=DeviceAccessSession(); session.notice="";session.error="";render() }
        }
        val list = state.registry ?: return
        val owner = list.getBoolean("owner")
        val dash=list.optJSONObject("dashboard")
        val role=dash?.optString("role")
        val rows = list.getJSONArray("devices")
        if (!state.adding) {
            if(dash!=null){
                text(deviceRole(role.orEmpty())+" · "+tr("Этот профиль"),16,true)
                text(tr("Статус на момент обновления. Копии одного ключа отображаются как одно устройство."),14,false,palette.muted)
            } else text(if (owner) tr("Здесь показаны только приглашённые устройства. Терминал доступен владельцу.")
                else tr("Вам доступен только собственный профиль. Изменить права может владелец."))
            fun date(at:Long)=java.text.DateFormat.getDateTimeInstance().format(java.util.Date(at*1000))
            if (rows.length() == 0) text(tr("Приглашённых устройств пока нет."))
            for (i in 0 until rows.length()) {
                val row=rows.getJSONObject(i)
                val access=row.getJSONObject("access")
                val pending=!row.isNull("expires")
                val id=row.getString("id")
                val policy=row.optJSONObject("policy")
                val view=dash?.getJSONObject("states")?.optJSONObject(id)
                val mine=dash?.optString("me")==id
                val paused=policy?.optBoolean("paused")==true
                val status=when {
                    paused -> tr("Доступ приостановлен")
                    view?.optBoolean("online")==true -> tr("Подключено")
                    !pending && row.isNull("setup_until") && view?.isNull("online")==false -> tr("Нет активных сеансов")
                    !row.isNull("setup_until") -> if (row.getLong("setup_until")*1000 > System.currentTimeMillis()) tr("Ожидает подключения") else tr("Срок истёк")
                    !pending -> tr("Доступ выдан")
                    row.getLong("expires") * 1000 > System.currentTimeMillis() -> tr("Ожидает подключения")
                    else -> tr("Срок истёк")
                }
                val rights=if(row.isNull("relay"))deviceRights(access) else tr("Только пересылка до следующего сервера")
                val title=access.getString("name")+(if(mine)" · "+tr("Это устройство") else "")
                val hw=policy?.optString("hardware").orEmpty().replace("FS ",tr("Раздел")+" ")
                val detail=listOfNotNull(if(policy!=null && row.isNull("relay"))deviceRole(policy.getString("role")) else null,rights).joinToString(" · ")
                val opened=state.expanded==id
                val label=android.text.SpannableStringBuilder()
                fun line(value:String,color:Int,size:Int){
                    if(label.isNotEmpty())label.append("\n")
                    val start=label.length
                    label.append(value)
                    label.setSpan(android.text.style.ForegroundColorSpan(color),start,label.length,android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    label.setSpan(android.text.style.AbsoluteSizeSpan(size,true),start,label.length,android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                }
                line(title,palette.text,17)
                line(status,palette.accent,14)
                line(detail,palette.text,14)
                if(hw.isNotBlank())line(hw,palette.muted,13)
                line(if(opened)tr("Свернуть") else tr("Подробнее"),palette.accent,13)
                body.addView(Button(this).apply{
                    text=label; isAllCaps=false;gravity=Gravity.START or Gravity.CENTER_VERTICAL
                    setPadding(dp(16),dp(14),dp(16),dp(14));setLineSpacing(dp(2).toFloat(),1.1f)
                    background=palette.panel(palette.surface,dp(16).toFloat())
                    setOnClickListener{state.expanded=if(opened)"" else id;render()}
                },LinearLayout.LayoutParams(-1,-2).apply{topMargin=dp(12)})
                if(!opened)continue
                text(tr("Идентификатор")+" · "+id.take(8),14,false,palette.muted)
                if(policy!=null) {
                    val issuer=policy.optString("issuer")
                    if(issuer.isNotEmpty()) text(tr("Пригласил · {0}",if(issuer=="owner")deviceRole("owner") else policy.optString("issuer_name")+" · "+issuer.take(8)))
                    if(policy.optLong("created")>0) text(tr("Приглашение · {0}",date(policy.getLong("created"))),14,false,palette.muted)
                    if(policy.optLong("claimed")>0) text(tr("Активация · {0}",date(policy.getLong("claimed"))),14,false,palette.muted)
                    if(policy.optBoolean("detached")) text(tr("Управляет главный владелец"))
                }
                val started = list.optJSONObject("last_started")?.optLong(row.getString("id")) ?: 0L
                if (started > 0) text(tr("Последний запуск · {0}",
                    java.text.DateFormat.getDateTimeInstance().format(java.util.Date(started * 1000))),14,false,palette.muted)
                if(if(dash==null)owner else view?.optBoolean("manageable")==true) {
                    if(dash!=null && !pending && row.isNull("setup_until")) {
                        if(access.getBoolean("tunnel") && access.getBoolean("files") && (policy==null || policy.optString("role")=="guest")) {
                            for(keep in listOf(true,false)) button(if(keep)tr("Только туннель") else tr("Только файлы")){
                                state.keepTunnel=keep;state.operation="limit";state.confirmation=row;render()
                            }
                        }
                        button(if(paused)tr("Возобновить") else tr("Приостановить")){
                            state.operation="change";state.confirmation=row;render()
                        }
                    }
                    button(if(pending)tr("Отменить приглашение") else tr("Отозвать доступ")) {
                        state.operation=if(!pending && dash!=null)"remove" else "revoke"
                        state.confirmation=row; render()
                    }
                }
            }
            val events=dash?.optJSONArray("events")
            if(events!=null && events.length()>0) {
                button(tr("История доступа")) {state.history=!state.history;render()}
                if(state.history) for(i in 0 until events.length()){
                    val e=events.getJSONObject(i)
                    val actor=e.getString("actor")
                    val author=(0 until rows.length()).map {rows.getJSONObject(it)}.find {it.getString("id")==actor}
                    val by=if(actor=="owner")deviceRole("owner") else listOfNotNull(
                        author?.getJSONObject("access")?.getString("name"),actor.take(8)
                    ).joinToString(" · ")
                    text(deviceEvent(e.getString("action"))+" · "+e.getString("name")+" · "+e.getString("id").take(8),14,true)
                    text(date(e.getLong("at"))+" · "+by,14,false,palette.muted)
                }
            }
        }
        if (!owner) return
        list.optJSONObject("invitation_block")?.let {
            if (role!="master" || it.optString("reason")!="management") text(invitationRestriction(it))
            if (role=="master" && it.optString("reason")=="management") {
                val index=it.getInt("hop")-1
                val store=SettingsStore(this)
                val hop=runCatching { store.route(state.serverId).dropLast(1).getOrNull(index) }.getOrNull()
                if(hop!=null) {
                    text(tr("Для приглашения выберите отдельный профиль мастера на этом узле. Ключ пересылки останется прежним."))
                    var offered=false
                    for(profile in store.servers()) {
                        val candidate=SshEndpoint(profile,SettingsStore(this,profile.id).fingerprint)
                        if(!matchesControl(hop,candidate)) continue
                        offered=true
                        button(tr("Проверить мастер-доступ · {0}",profile.name)) {
                            state.controls[index]=profile.id
                            session.manage("list")
                        }
                    }
                    if(!offered)text(tr("Попросите владельца добавить профиль мастера на промежуточном сервере."))
                }
            }
            return
        }
        if(!state.adding)return
        val scope=if(role=="manager") (0 until rows.length()).map {rows.getJSONObject(it)}
            .first {it.getString("id")==dash?.getString("me")}.getJSONObject("access") else null
        field(tr("Название устройства"),state.name,R.id.invited_device_name,true) { state.name=it }
        body.findViewById<EditText>(R.id.invited_device_name).apply {
            typeface=Typeface.DEFAULT
            hint=tr("Например, ТВ в гостиной")
            setHintTextColor(palette.muted)
        }
        fun permission(title:String,detail:String,value:Boolean,change:(Boolean)->Unit) {
            val label=android.text.SpannableString("$title\n$detail").apply {
                setSpan(android.text.style.StyleSpan(Typeface.BOLD),0,title.length,0)
                setSpan(android.text.style.ForegroundColorSpan(palette.muted),title.length,length,0)
                setSpan(android.text.style.RelativeSizeSpan(0.91f),title.length,length,0)
            }
            body.addView(CheckBox(this).apply {
                text=label
                textSize=15f
                setTextColor(palette.text)
                setPadding(dp(10),dp(10),dp(10),dp(10))
                setLineSpacing(dp(2).toFloat(),1.08f)
                minimumHeight=dp(56)
                fun paint(selected:Boolean){
                    background=palette.panel(if(selected)palette.sky else palette.surface,dp(14).toFloat())
                }
                isChecked=value
                paint(value)
                setOnCheckedChangeListener { _, checked -> paint(checked);change(checked) }
            },LinearLayout.LayoutParams(-1,-2).apply{topMargin=dp(10)})
        }
        if(role=="master" || role=="owner") {
            val roles=if(role=="owner")listOf("guest","manager","master") else listOf("guest","manager")
            button(tr("Роль")+" · "+deviceRole(state.role)) {
                android.app.AlertDialog.Builder(this).setTitle(tr("Роль"))
                    .setSingleChoiceItems(roles.map(::deviceRole).toTypedArray(),roles.indexOf(state.role)){ dialog,index ->
                        state.role=roles[index];dialog.dismiss();render()
                    }.create().showWithRemoteFocus()
            }
            text(when(state.role){
                "master"->tr("Мастер управляет всеми участниками и организаторами. Может выдавать доступ к туннелю и файлам. Терминал недоступен.")
                "manager"->tr("Организатор приглашает участников в пределах своих прав и управляет только ими.")
                else->tr("Участник пользуется выбранными функциями и не может приглашать других.")
            },14,false,palette.muted)
        }
        if(scope?.optBoolean("tunnel")!=false){
            permission(tr("Туннель"),tr("Подключать приложения через сервер"),state.tunnel){ state.tunnel=it }
        }
        if(scope?.optBoolean("files")!=false){
            permission(tr("Файлы"),tr("Открывать, менять и удалять файлы"),state.files){ state.files=it }
        }
        button(tr("Создать приглашение"),true) {
            require(state.tunnel || state.files) { tr("Выберите хотя бы одно разрешение.") }
            require(validDeviceName(state.name)) { tr("Введите до 40 символов. Используйте буквы, цифры, пробелы и знаки . _ ( ) -") }
            showCode=false
            session.manage("invite")
        }
        button(tr("Назад")){ state.adding=false;session.error="";render() }
    }

    private fun importUi(){
        if(session.done){
            setResult(RESULT_OK)
            text(tr("Серверы добавлены"),20,true);text(if(session.filesOnly)tr("Откройте «Файлы» и выберите добавленный сервер. Доступ к туннелю не выдан.") else tr("Существующие подключения сохранены. Выберите сервер и проверьте соединение."))
            if(session.needsPassphrase)text(tr("SSH-ключ защищён парольной фразой. После импорта откройте сервер → «Парольная фраза ключа»."))
            button(tr("Готово"),true){setResult(RESULT_OK);finish()};return
        }
        val preview=session.preview
        if(preview!=null){
            val invitation=preview.optJSONObject("invitation")
            if(invitation!=null) {
                text(deviceRights(invitation),20,true)
                if(invitation.optBoolean("metadata")){
                    text(deviceRole(when{invitation.optBoolean("master")->"master";invitation.optBoolean("manager")->"manager";else->"guest"}),16,true)
                    text(tr("При активации сервер получит модель, систему и объёмы памяти и раздела, если они доступны."))
                }
                text(tr("Сверьте отпечаток с владельцем. После подтверждения устройство создаст свой ключ и использует приглашение."))
            } else text(tr("Будут добавлены серверы"),20,true)
            val servers=preview.getJSONArray("servers")
            if(invitation!=null && servers.length()>1) text(tr("Сверьте все серверы цепочки. Промежуточные ключи разрешают только пересылку к следующему серверу."))
            for(index in 0 until servers.length()){
                val server=servers.getJSONObject(index)
                text(server.getString("name"),18,true)
                text("${server.getString("user")}@${server.getString("host")}:${server.getInt("port")}")
                if(invitation!=null) text(server.getString("host_key_sha256"))
                if(server.optBoolean("key_encrypted"))text(tr("SSH-ключ защищён парольной фразой. После импорта откройте сервер → «Парольная фраза ключа»."))
                if(!server.isNull("jump_id")){
                    val parent=(0 until servers.length()).map{servers.getJSONObject(it)}.first{it.getString("id")==server.getString("jump_id")}
                    text(tr("Через {0}", parent.getString("name")))
                }
            }
            text(tr("Добавляйте только настройки от доверенного отправителя. Существующие серверы не будут заменены."))
            button(if(invitation!=null)tr("Принять приглашение") else tr("Добавить серверы"),true){session.importProfiles()}
            button(tr("Назад")){session.leavePreview();render()};return
        }
        if(session.receivedFromTvPairing && !session.busy) session.leavePreview()
        if(session.receivedFromTvPairing) return
        if(tv && session.invitationOnly) button(tr("Подключить с телефона"),true) {
            session.error=""
            receiveFromPhone()
        }
        if(tv && session.invitationOnly) text(tr("На телевизоре откройте «Принять приглашение» → «Открыть файл». Перенесите файл на флешке и введите код отдельно."))
        if(!session.invitationOnly) text(tr("Приглашение создаст отдельный ключ. При обычном переносе профиля копируется существующий ключ."))
        text(tr("Вставьте ссылку или откройте файл .stprofile. Код переноса получите у отправителя отдельно."))
        if(!tv&&packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY))button(tr("Сканировать QR-код"),true){
            IntentIntegrator(this).setDesiredBarcodeFormats(IntentIntegrator.QR_CODE).setPrompt(tr("Наведите камеру на QR-код Secret Tunnel"))
                .setBeepEnabled(false).setOrientationLocked(false).initiateScan()
        }
        button(tr("Открыть файл")){
            try{startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).setType("*/*").addCategory(Intent.CATEGORY_OPENABLE),201)}
            catch(_:ActivityNotFoundException){
                try{startActivityForResult(Intent(Intent.ACTION_GET_CONTENT).setType("*/*").addCategory(Intent.CATEGORY_OPENABLE),201)}
                catch(_:ActivityNotFoundException){error(tr("На устройстве нет выбора файлов. Установите файловый менеджер или вставьте ссылку переноса."))}
            }
        }
        field(tr("Ссылка переноса"),session.payload,2101,false){session.payload=it}
        field(tr("Код переноса"),session.code,2102,true){session.code=it}
        button(tr("Расшифровать и проверить"),true){session.unlock()}
    }
    private fun exportUi(){
        if(DeviceKeyVault(this).locked){
            text(tr("Сначала подтвердите доступ к SSH-ключам отпечатком или кодом устройства."))
            button(tr("Подтвердить доступ к сохранённым фразам"),true){
                startActivityForResult(Intent(this,AppUnlockActivity::class.java).putExtra("mode","keys"),205)
            }
            return
        }
        val exported=session.exported
        if(exported==null){
            text(tr("Подключение включает ключ доступа. Получатель сможет войти на ваш сервер."))
            text(tr("Промежуточные серверы цепочки добавятся автоматически. Код переноса передайте отдельно."))
            button(tr("Подготовить перенос"),true){session.prepareExport(requireNotNull(session.exportIds))};return
        }
        text(tr("Серверов в переносе: {0}", exported.getInt("server_count")))
        if(exported.optInt("encrypted_keys")>0)text(tr("SSH-ключи сохраняют своё шифрование. После импорта введите их парольные фразы в редакторе сервера. Фразы не входят в пакет переноса."))
        session.qr?.let{bitmap->
            body.addView(ImageView(this).apply{setImageBitmap(bitmap);contentDescription=tr("Зашифрованные настройки серверов");setBackgroundColor(android.graphics.Color.WHITE)},LinearLayout.LayoutParams(dp(300),dp(300)).apply{gravity=Gravity.CENTER_HORIZONTAL;topMargin=dp(16)})
        }?:text(tr("Настройки слишком велики для QR-кода. Передайте ссылку или файл."))
        button(tr("Скопировать ссылку")){copy(exported.getString("link"),tr("Ссылка переноса"))}
        button(tr("Поделиться ссылкой")){
            startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT,exported.getString("link")),tr("Передать зашифрованные настройки")))
        }
        button(tr("Сохранить файл"),true){startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).setType("application/octet-stream").addCategory(Intent.CATEGORY_OPENABLE).putExtra(Intent.EXTRA_TITLE,"SecretTunnel-servers.stprofile"),202)}
        button(tr("Поделиться файлом")){
            val directory=File(cacheDir,"profile-transfers").apply{mkdirs()}
            val file=File(directory,"SecretTunnel-servers.stprofile");file.writeText(exported.getString("link"))
            val uri=FileProvider.getUriForFile(this,"${packageName}.updates",file)
            startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("application/octet-stream").putExtra(Intent.EXTRA_STREAM,uri)
                .apply{clipData=ClipData.newUri(contentResolver,tr("Зашифрованные серверы"),uri)}.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),tr("Передать зашифрованные настройки")))
        }
        text(tr("Код переноса"),18,true)
        text(tr("Сохраните его отдельно от ссылки или файла. После закрытия окна код этого переноса нельзя восстановить."))
        if(showCode)text(exported.getString("code"),20,true).apply{typeface=Typeface.MONOSPACE;setTextIsSelectable(true);isSaveEnabled=false}
        button(if(showCode)tr("Скрыть код") else tr("Показать код")){showCode=!showCode;render()}
        button(tr("Скопировать код")){copy(exported.getString("code"),tr("Код переноса"))}
    }
    private fun copy(value:String,label:String){
        val clip=ClipData.newPlainText(label,value)
        if(android.os.Build.VERSION.SDK_INT>=33)clip.description.extras=android.os.PersistableBundle().apply{putBoolean(ClipDescription.EXTRA_IS_SENSITIVE,true)}
        (getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(clip)
        Toast.makeText(this,tr("Скопировано"),Toast.LENGTH_SHORT).show()
    }
    private fun text(value:String,size:Int=14,bold:Boolean=false,color:Int=palette.text):TextView=TextView(this).apply{
        text=value;textSize=size.toFloat();setTextColor(color);if(bold)typeface=Typeface.create("sans-serif-medium",Typeface.NORMAL)
        body.addView(this,LinearLayout.LayoutParams(-1,-2).apply{topMargin=dp(12)})
    }
    private fun button(title:String,primary:Boolean=false,action:()->Unit){
        body.addView(Button(this).apply{
            text=title;isAllCaps=false;minimumHeight=dp(50);setTextColor(if(primary)palette.onAccent else palette.accent)
            background=palette.panel(if(primary)palette.accent else palette.raised,dp(14).toFloat());isEnabled=!session.busy
            setOnClickListener{try{action()}catch(error:Exception){session.error=error.message?:tr("Операция недоступна");render()}}
        },LinearLayout.LayoutParams(-1,-2).apply{topMargin=dp(12)})
    }
    private fun field(title:String,value:String,idValue:Int,code:Boolean,changed:(String)->Unit){
        text(title,13,true,palette.muted)
        body.addView(EditText(this).apply{
            id=idValue;setText(value);setTextColor(palette.text);isSaveEnabled=false;importantForAutofill=View.IMPORTANT_FOR_AUTOFILL_NO
            inputType=InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or if(code)InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD else InputType.TYPE_TEXT_FLAG_MULTI_LINE
            imeOptions=imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
            setSingleLine(code);maxLines=if(code)1 else 4;isEnabled=!session.busy
            filters=arrayOf(android.text.InputFilter.LengthFilter(if(code)128 else MAX_TRANSFER_BYTES))
            background=palette.panel(palette.surface,dp(12).toFloat());setPadding(dp(12),dp(12),dp(12),dp(12))
            addTextChangedListener(object:TextWatcher{override fun beforeTextChanged(s:CharSequence?,start:Int,count:Int,after:Int){};override fun onTextChanged(s:CharSequence?,start:Int,before:Int,count:Int){changed(s.toString())};override fun afterTextChanged(s:Editable?){} })
        },LinearLayout.LayoutParams(-1,-2).apply{topMargin=dp(8)})
    }
    @Deprecated("Platform activity result") override fun onActivityResult(requestCode:Int,resultCode:Int,data:Intent?){
        super.onActivityResult(requestCode,resultCode,data)
        if(requestCode==205){render();return}
        val scanned=IntentIntegrator.parseActivityResult(requestCode,resultCode,data)
        if(scanned!=null && session.devices!=null) {
            val invite=session.devices?.invitation
            val token=scanned.contents
            val allowed=scanningTv && token!=null && invite!=null
            scanningTv=false
            if(allowed && token!=null && invite!=null) session.work {
                try {
                    require(!DeviceKeyVault(this).locked)
                    require(invite.getJSONObject("device").getLong("expires")*1000>System.currentTimeMillis())
                    TvPairing.scan(token).send(invite.getString("link"),invite.getString("code"))
                    session.notice=tr("Приглашение передано. Проверьте права на телевизоре и подтвердите подключение.")
                } catch (_:Exception) { session.error=transferError() }
            }
            return
        }
        if(scanned!=null){if(scanned.contents!=null){session.payload=scanned.contents.take(MAX_TRANSFER_BYTES+1);session.preview=null;render()};return}
        if(resultCode!=RESULT_OK)return
        val uri=data?.data?:return
        if(requestCode==201)session.work{
            val bytes=contentResolver.openInputStream(uri)?.use{stream->
                val output=java.io.ByteArrayOutputStream();val block=ByteArray(8192)
                while(output.size()<=MAX_TRANSFER_BYTES){val count=stream.read(block);if(count<0)break;output.write(block,0,count)}
                output.toByteArray()
            }?:error(tr("Не удалось открыть файл"))
            require(bytes.size<=MAX_TRANSFER_BYTES){tr("Файл больше 1 МБ")}
            session.payload=bytes.toString(Charsets.UTF_8);session.preview=null
        }
        if(requestCode==202 || requestCode==203)session.work{
            val transfer=if(requestCode==203) session.devices?.invitation else session.exported
            val encrypted=requireNotNull(transfer){tr("Срок приглашения истёк. Обновите список устройств.")}.getString("link")
            contentResolver.openOutputStream(uri,"wt")?.use{it.write(encrypted.toByteArray(Charsets.UTF_8))}?:error(tr("Не удалось сохранить файл"))
            session.notice=tr("Зашифрованный файл сохранён")
        }
    }
}
