package dev.secrettunnel.android

import android.app.AlertDialog
import android.content.ClipboardManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.View
import android.webkit.*
import android.widget.*
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.util.UUID

/** The offline renderer sees terminal bytes, never keys or SSH connection settings. */
class TerminalActivity:LocalizedActivity(){
 private lateinit var web:WebView
 private lateinit var store:SettingsStore
 private lateinit var profiles:Spinner
 private lateinit var connect:Button
 private lateinit var status:TextView
 private val main=Handler(Looper.getMainLooper())
 @Volatile private var session=""
 private var loaded=false
 private var pending=false
 private var ended=false
 private var selected=""
 override fun onCreate(state:Bundle?){
  val dark=SettingsStore(this).appearance.isDark(resources.configuration)
  setTheme(if(dark)R.style.Theme_SecretTunnel_Dark else R.style.Theme_SecretTunnel_Light)
  super.onCreate(state);store=SettingsStore(this)
  val palette=Palette.forContext(this,dark)
  val body=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL;setBackgroundColor(palette.background)}
  val phone = PhoneUi(this, palette)
  val tv = isTunnelTelevision()
  window.statusBarColor = palette.background
  window.navigationBarColor = palette.background
  androidx.core.view.WindowCompat.getInsetsController(window, window.decorView).apply {
   isAppearanceLightStatusBars = !dark
   isAppearanceLightNavigationBars = !dark
  }
  val head = LinearLayout(this).apply {
   gravity = android.view.Gravity.CENTER_VERTICAL
   setPadding(phone.dp(4), phone.dp(4), phone.dp(12), phone.dp(4))
  }
  if (tv) head.addView(Button(this).apply { text="‹";contentDescription=tr("Ещё");setOnClickListener{leave()} })
  else head.addView(phone.iconButton("back",tr("Назад")) { leave() })
  head.addView(phone.title(tr("SSH-терминал"),21),LinearLayout.LayoutParams(0,-2,1f))
  body.addView(head)
  val entries=store.servers();selected=store.activeProxy?.serverId?:entries.firstOrNull()?.id.orEmpty()
  profiles=Spinner(this).apply{adapter=ArrayAdapter(this@TerminalActivity,android.R.layout.simple_spinner_dropdown_item,entries.map{it.name});setSelection(entries.indexOfFirst{it.id==selected}.coerceAtLeast(0));onItemSelectedListener=object:AdapterView.OnItemSelectedListener{override fun onNothingSelected(parent:AdapterView<*>?){};override fun onItemSelected(parent:AdapterView<*>?,view:View?,n:Int,id:Long){selected=entries[n].id}}}
  profiles.minimumHeight = phone.dp(48)
  profiles.contentDescription = tr("Сервер")
  connect=Button(this).apply{text=tr("Подключить");isEnabled=entries.isNotEmpty();setOnClickListener{if(session.isEmpty()||ended){close();open()}else close()}}
  val keys = Button(this).apply{text=tr("Ключи SSH");setOnClickListener{
   val endpoints=runCatching{store.route(selected)}.getOrElse{return@setOnClickListener}
   AlertDialog.Builder(this@TerminalActivity).setTitle(tr("Ключи SSH")).setItems(endpoints.map{it.profile.name}.toTypedArray()){_,n->KeyUnlockDialog.show(this@TerminalActivity,this@TerminalActivity,SettingsStore(this@TerminalActivity,endpoints[n].profile.id))}.show()
  }}
  if (tv) {
   body.addView(profiles)
   body.addView(connect)
   body.addView(keys)
  } else {
   head.addView(keys.apply { phone.style(this); background = palette.feedback(context, android.graphics.Color.TRANSPARENT, 12) })
   val controls = phone.surface().apply {
    orientation = if (resources.configuration.fontScale > 1.3f) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
    gravity = android.view.Gravity.CENTER_VERTICAL
    setPadding(phone.dp(6),phone.dp(6),phone.dp(6),phone.dp(6))
    addView(profiles, if (orientation == LinearLayout.VERTICAL) phone.space() else LinearLayout.LayoutParams(0,-2,1f))
    phone.style(connect,primary=true)
    addView(connect, if (orientation == LinearLayout.VERTICAL) phone.space() else LinearLayout.LayoutParams(-2,-2))
   }
   body.addView(controls,phone.space(4).apply { marginStart = phone.dp(12);marginEnd = phone.dp(12) })
  }
  status=TextView(this).apply{text=tr("В фоне терминал отключается. Для длительных задач используйте tmux на сервере.");setTextColor(palette.text);setPadding(12,4,12,8)}
  if (!tv) {
   status.textSize = 13f
   status.setTextColor(palette.muted)
   status.setPadding(phone.dp(16),phone.dp(10),phone.dp(16),phone.dp(10))
  }
  body.addView(status)
  web=WebView(this).apply{
   settings.javaScriptEnabled=true;settings.allowFileAccess=false;settings.allowContentAccess=false;settings.domStorageEnabled=false;settings.mixedContentMode=WebSettings.MIXED_CONTENT_NEVER_ALLOW
   settings.blockNetworkLoads=true;settings.setSupportMultipleWindows(false)
   addJavascriptInterface(Bridge(),"TerminalBridge")
   webViewClient=object:WebViewClient(){
    override fun shouldOverrideUrlLoading(view:WebView,request:WebResourceRequest)=true
    override fun shouldInterceptRequest(view:WebView,request:WebResourceRequest):WebResourceResponse{
     val path=request.url.path.orEmpty();val valid=request.url.scheme=="https"&&request.url.host=="terminal.invalid"&&path in listOf("/terminal/index.html","/terminal/terminal.js","/terminal/terminal.css")
     if(!valid)return WebResourceResponse("text/plain","UTF-8",403,"Blocked",emptyMap(),ByteArrayInputStream(byteArrayOf()))
     return WebResourceResponse(when{path.endsWith(".js")->"application/javascript";path.endsWith(".css")->"text/css";else->"text/html"},"UTF-8",assets.open(path.removePrefix("/")))
    }
   }
   loadUrl("https://terminal.invalid/terminal/index.html")
  }
  body.addView(web,LinearLayout.LayoutParams(-1,0,1f));setContentView(body)
 }
 private fun js(method:String,value:Any,extra:String=""){if(loaded&&!isDestroyed)web.evaluateJavascript("window.SecretTerminal."+method+"("+JSONObject.quote(value.toString())+extra+")",null)}
 private fun open(){
  if(pending)return
  val server=selected
  val id=UUID.randomUUID().toString().replace("-","");session=id;pending=true;ended=false;update(true);status.text=tr("Подключаемся…")
  Thread{
   try{
    NativeBridge.requireAvailable()
    store.withSshConfig(store.route(server)){config->
     if(session!=id)return@withSshConfig
     val result=TerminalApi.request(TerminalCommand.Open(id,TerminalSize(80,24)),config.toString()).json()
     check(!result.has("error")){result.optString("error")}
     main.post{if(session==id)js("session",id)}
     // Keep temporary decrypted key files until route authentication completes.
     while(session==id){val frame=action(JSONObject().put("op","status"),id);if(frame.has("error")||frame.optString("phase")!="connecting")break;Thread.sleep(100)}
    }
   }catch(e:Exception){main.post{if(session==id){status.text=ConnectionMessages.describe(e.message.orEmpty());close(false)}}}
   finally{main.post{pending=false}}
  }.start()
 }
 private fun action(request:JSONObject,id:String=session):JSONObject = try {
  val command=when(request.getString("op")){
   "poll"->TerminalCommand.Poll(id,request.getLong("ack"))
   "status"->TerminalCommand.Status(id)
   "input"->TerminalCommand.Input(id,request.getString("data"))
   "resize"->request.getJSONObject("size").let{TerminalCommand.Resize(id,TerminalSize(it.getLong("cols"),it.getLong("rows")))}
   "close"->TerminalCommand.Close(id)
   "touch"->TerminalCommand.Touch(id)
   else->throw DriveFailure(DriveErrorCode.INVALID_REQUEST,"Некорректный запрос терминала.")
  }
  TerminalApi.request(command).json()
 }catch(error:DriveFailure){JSONObject().put("error",error.message).put("code",error.code.wire)}
 private fun update(running:Boolean){profiles.isEnabled=!running;connect.text=tr(if(running)"Отключить" else "Подключить")}
 private fun close(clear:Boolean=true){val id=session;session="";if(id.isNotEmpty())runCatching{action(JSONObject().put("op","close"),id)};if(clear)js("session","");update(false)}
 inner class Bridge{
  @JavascriptInterface fun post(raw:String){if(raw.length>100_000)return;main.post{
   if(isDestroyed)return@post
   try{val msg=JSONObject(raw);if(msg.optString("type")!="ready"&&msg.optString("id")!=session)return@post;when(msg.optString("type")){
    "ready"->{loaded=true;js("language",AppLocalization.language.code);if(session.isNotEmpty())js("session",session)}
    "clipboard"->{val clip=getSystemService(CLIPBOARD_SERVICE) as ClipboardManager;clip.primaryClip?.getItemAt(0)?.coerceToText(this@TerminalActivity)?.let{js("paste",it.toString())}}
    "confirmPaste"->{val text=msg.optString("text");val owner=session;AlertDialog.Builder(this@TerminalActivity).setMessage(tr("Вставка может выполнить несколько команд. Продолжить?")).setPositiveButton(tr("Вставить")){_,_->if(session==owner)js("paste",text,",true")}.setNegativeButton(tr("Отмена"),null).show()}
    else->{if(session.isEmpty())return@post;val request=when(msg.optString("type")){
     "poll"->JSONObject().put("op","poll").put("ack",msg.getLong("ack"))
     "input"->JSONObject().put("op","input").put("data",msg.getString("data"))
     "resize"->JSONObject().put("op","resize").put("size",JSONObject().put("cols",msg.getInt("cols")).put("rows",msg.getInt("rows")))
     else->return@post}
     val result=action(request)
     if(result.has("error"))js("error",result.optString("error"))
     else if(msg.optString("type")=="poll"){
      web.evaluateJavascript("window.SecretTerminal.receive("+result.toString()+")",null)
      val phase=result.optString("phase");if(phase=="closed"||phase=="failed"){status.text=if(result.isNull("reason"))tr("Сессия завершена")else result.optString("reason");ended=true;update(false)}
     }
    }
   }}catch(e:Exception){status.text=e.message.orEmpty()}
  }}
 }
 private fun leave(){if(session.isEmpty())finish()else AlertDialog.Builder(this).setMessage(tr("Отключить SSH-терминал?")).setPositiveButton(tr("Отключить")){_,_->close();finish()}.setNegativeButton(tr("Отмена"),null).show()}
 @Deprecated("Deprecated in Java") override fun onBackPressed(){leave()}
 override fun onStop(){close();super.onStop()}
 override fun onDestroy(){close();web.removeJavascriptInterface("TerminalBridge");web.destroy();super.onDestroy()}
}
