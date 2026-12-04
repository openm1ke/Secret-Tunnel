package dev.secrettunnel.android

import android.content.Intent
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.ScrollView
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Disposable AVD only: observations are synthetic; no VPN or credentials are installed. */
@RunWith(AndroidJUnit4::class)
class PrivacyStatusUiTest {
    private fun inspect(language:AppLanguage,appearance:Appearance,suffix:String) {
        val instrument=InstrumentationRegistry.getInstrumentation();val context=instrument.targetContext
        assumeTrue(context.packageName.endsWith(".testbuild")&&android.os.Build.MODEL.contains("sdk",true)&&
            InstrumentationRegistry.getArguments().getString("runPrivacyUi")=="true")
        assumeTrue(!TunnelVpnService.active&&!TunnelVpnService.nativeStatusAvailable)
        val store=SettingsStore(context);val oldAppearance=store.appearance;val oldLanguage=AppLocalization.language;val oldPhase=TunnelVpnService.phase
        store.appearance=appearance;AppLocalization.select(context,language)
        val activity=instrument.startActivitySync(Intent(context,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)) as MainActivity
        fun views(v:View):List<View> = listOf(v)+if(v is ViewGroup)(0 until v.childCount).flatMap{views(v.getChildAt(it))}else emptyList()
        fun texts()=views(activity.window.decorView).filterIsInstance<TextView>().joinToString("\n"){it.text}
        val status=JSONObject("""{"running":true,"dns":{"resolver":"9.9.9.9","domains":"selected"},"health":{"heartbeat":"confirmed"},"checks":{"running":false,"report":{"tcp":{"status":"passed","ms":21},"udp":{"status":"failed","detail":"fixture UDP timeout"},"dns":{"status":"passed","ms":32},"ipv6":{"status":"unsupported"}}},"ssh_security":{"bootstrap_dns":true,"hops":[{"name":"Entry","trust":"pinned","algorithms":{"cipher":"chacha20-poly1305@openssh.com","kex":"curve25519-sha256","host_key":"ssh-ed25519"}},{"name":"Demo exit","trust":"unverified","algorithms":{"cipher":"chacha20-poly1305@openssh.com","kex":"curve25519-sha256","host_key":"ssh-ed25519"}}]}}""")
        status.getJSONObject("checks").getJSONObject("report").put("checked_at",System.currentTimeMillis()/1000)
        val sample=MainActivity::class.java.getDeclaredField("lastStatusSampleAt").apply{isAccessible=true}
        fun refresh()=MainActivity::class.java.getDeclaredMethod("refreshPrivacy",TrafficMeter.Rate::class.java).apply{isAccessible=true}.invoke(activity,TrafficMeter.Rate(1024.0,512.0))
        fun screenshot(name:String) {
            instrument.waitForIdleSync()
            val drawn=java.util.concurrent.CountDownLatch(1)
            instrument.runOnMainSync {
                android.view.Choreographer.getInstance().postFrameCallback {
                    android.view.Choreographer.getInstance().postFrameCallback { drawn.countDown() }
                }
            }
            assertTrue("Privacy frame was not drawn",drawn.await(5,java.util.concurrent.TimeUnit.SECONDS))
            val deadline=SystemClock.elapsedRealtime()+5000
            while(instrument.uiAutomation.rootInActiveWindow?.packageName?.toString()!=context.packageName&&SystemClock.elapsedRealtime()<deadline)Thread.sleep(50)
            assertEquals(context.packageName,instrument.uiAutomation.rootInActiveWindow?.packageName?.toString())
            if(!name.endsWith("-details"))assertFalse("Accessibility still shows the previous page",instrument.uiAutomation.rootInActiveWindow!!.findAccessibilityNodeInfosByText("Entry → Demo exit").isEmpty())
            instrument.uiAutomation.takeScreenshot()?.let{bitmap->File(context.filesDir,"privacy-$name.png").outputStream().use{bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)};bitmap.recycle()}?:fail("No screenshot")
        }
        try {
            instrument.runOnMainSync {
                TunnelVpnService.phase="Работает"
                MainActivity::class.java.getDeclaredField("lastStatus").apply{isAccessible=true}.set(activity,status)
                sample.set(activity,SystemClock.elapsedRealtime())
                val link=views(activity.window.decorView).filterIsInstance<Button>().first{it.text==tr("Приватность")}
                assertTrue(link.performClick());refresh()
                assertTrue(texts().contains("Entry → Demo exit"));assertTrue(texts().contains("chacha20-poly1305"))
                assertTrue(texts().contains(tr("Ключ хоста не проверен")))
                assertTrue(views(activity.window.decorView).filterIsInstance<Button>().first{it.text==tr("Проверить соединение")}.isEnabled)
            }
            screenshot(suffix)
            instrument.runOnMainSync {
                views(activity.window.decorView).filterIsInstance<ScrollView>().last().scrollTo(0,2000)
            }
            screenshot("$suffix-details")
            instrument.runOnMainSync {
                status.getJSONObject("ssh_security").getJSONArray("hops").getJSONObject(0).put("name","New entry")
                refresh()
                assertTrue(texts().contains(tr("Основной SSH")+" · New entry"))
                assertFalse(texts().contains(tr("Основной SSH")+" · Entry"))
                sample.set(activity,SystemClock.elapsedRealtime()-10_001);refresh()
                assertTrue(texts().contains(tr("Нет свежих данных от приложения")))
                assertFalse(texts().contains("chacha20-poly1305"));assertFalse(texts().contains("21 "+if(language==AppLanguage.ENGLISH)"ms" else "мс"))
                assertFalse(views(activity.window.decorView).filterIsInstance<Button>().first{it.text==tr("Проверить соединение")}.isEnabled)
                sample.set(activity,SystemClock.elapsedRealtime());TunnelVpnService.phase="Переподключение";refresh()
                assertFalse(texts().contains("chacha20-poly1305"));assertTrue(texts().contains(tr("Не подключён")))
                TunnelVpnService.phase="Работает";refresh()
                assertTrue(texts().contains("chacha20-poly1305"))
            }
        } finally {
            instrument.runOnMainSync{activity.finish()}
            TunnelVpnService.phase=oldPhase;store.appearance=oldAppearance;AppLocalization.select(context,oldLanguage)
        }
    }
    @Test fun russianLightAndRecovery()=inspect(AppLanguage.RUSSIAN,Appearance.LIGHT,"ru-light")
    @Test fun englishDarkAndFreshness()=inspect(AppLanguage.ENGLISH,Appearance.DARK,"en-dark")
}
