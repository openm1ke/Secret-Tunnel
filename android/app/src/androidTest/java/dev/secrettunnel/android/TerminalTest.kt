package dev.secrettunnel.android
import android.content.Intent
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.Button
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
@RunWith(AndroidJUnit4::class)
class TerminalTest{
 @Test fun realNativePtyAndOfflineScreen(){
  val context=InstrumentationRegistry.getInstrumentation().targetContext
  val fixture=File(context.filesDir,"terminal-qa/server.json");assumeTrue("Disposable fixture not supplied",fixture.exists())
  val config=JSONObject(fixture.readText());assertTrue(config.getString("user").startsWith("stterminalqa"))
  val store=SettingsStore(context);val scoped=SettingsStore(context,"terminal-qa")
  scoped.importKey(File(config.getString("key_path")).readBytes())
  store.saveServer(ServerProfile("terminal-qa","Ubuntu Terminal QA",config.getString("host"),config.getInt("port"),config.getString("user")));scoped.fingerprint=config.getString("host_key_sha256")
  store.saveProxy(ProxyProfile("terminal-qa","Ubuntu Terminal QA","terminal-qa",1080));store.activeProxyId="terminal-qa"
  fun views(v:View):List<View> = listOf(v)+if(v is ViewGroup)(0 until v.childCount).flatMap{views(v.getChildAt(it))}else emptyList()
  ActivityScenario.launch<TerminalActivity>(Intent(context,TerminalActivity::class.java)).use{scenario->
   Thread.sleep(1000)
   scenario.onActivity{a->val web=views(a.window.decorView).filterIsInstance<WebView>().single();web.evaluateJavascript("window.__output='';const receive=window.SecretTerminal.receive;window.SecretTerminal.receive=function(f){window.__output+=atob(f.data||'');return receive(f)}",null);views(a.window.decorView).filterIsInstance<Button>().first{it.text.toString()=="Подключить"}.performClick()}
   var id="";val deadline=android.os.SystemClock.elapsedRealtime()+35_000
   while(android.os.SystemClock.elapsedRealtime()<deadline){
    scenario.onActivity{a->val field=a.javaClass.getDeclaredField("session");field.isAccessible=true;id=field.get(a)as String}
    if(id.isNotEmpty()&&JSONObject(NativeBridge.terminalAction(JSONObject().put("op","status").put("id",id).toString())).optString("phase")=="ready")break
    Thread.sleep(100)
   }
   assertTrue(id.isNotEmpty())
   val ready=JSONObject(NativeBridge.terminalAction(JSONObject().put("op","status").put("id",id).toString()));assertEquals(ready.toString(),"ready",ready.optString("phase"))
   scenario.onActivity{a->views(a.window.decorView).filterIsInstance<WebView>().single().evaluateJavascript("window.TerminalBridge.post(JSON.stringify({type:'input',id:'"+id+"',data:btoa(\"printf 'ANDROID_%s\\\\n' TERMINAL; test -t 0 && echo PTY_OK\\r\")}))",null)}
   var matched=false;val outputDeadline=android.os.SystemClock.elapsedRealtime()+10_000
   while(android.os.SystemClock.elapsedRealtime()<outputDeadline&&!matched){
    val latch=java.util.concurrent.CountDownLatch(1)
    scenario.onActivity{a->views(a.window.decorView).filterIsInstance<WebView>().single().evaluateJavascript("window.__output.includes('ANDROID_TERMINAL') && window.__output.includes('PTY_OK')"){matched=it=="true";latch.countDown()}}
    latch.await(2,java.util.concurrent.TimeUnit.SECONDS);Thread.sleep(100)
   }
   assertTrue("WebView/native bridge did not render PTY output",matched)
   scenario.onActivity{a->val v=a.window.decorView;val image=android.graphics.Bitmap.createBitmap(v.width,v.height,android.graphics.Bitmap.Config.ARGB_8888);v.draw(android.graphics.Canvas(image));File(context.cacheDir,"terminal-qa.png").outputStream().use{image.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)};image.recycle()}
   scenario.moveToState(androidx.lifecycle.Lifecycle.State.CREATED)
   val closed=JSONObject(NativeBridge.terminalAction(JSONObject().put("op","status").put("id",id).toString()));assertTrue(closed.has("error"))
  }
 }
}
