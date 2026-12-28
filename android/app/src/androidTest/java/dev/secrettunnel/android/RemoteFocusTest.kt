package dev.secrettunnel.android

import android.content.Intent
import android.os.SystemClock
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Fresh, disposable mobile or TV emulator. No server, credentials or VPN. */
@RunWith(AndroidJUnit4::class)
class RemoteFocusTest {
    private val test = InstrumentationRegistry.getInstrumentation()
    private val context = test.targetContext
    private fun views(v: View): List<View> = listOf(v) + if (v is ViewGroup)
        (0 until v.childCount).flatMap { views(v.getChildAt(it)) } else emptyList()

    private fun await(label: String, condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 6000
        while (SystemClock.elapsedRealtime() < deadline) {
            var ready = false
            test.runOnMainSync { ready = condition() }
            if (ready) return
            SystemClock.sleep(60)
        }
        fail(label)
    }

    private fun runScreen(block: (MainActivity) -> Unit) {
        assumeTrue(context.packageName.endsWith(".testbuild") && android.os.Build.MODEL.contains("sdk",true))
        assumeTrue(InstrumentationRegistry.getArguments().getString("remoteFocus") == "true")
        assumeTrue(!TunnelVpnService.active && SettingsStore(context).servers().none { it.host.isNotBlank() })
        val activity = test.startActivitySync(Intent(context,MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)) as MainActivity
        try {
            await("Window not ready") { activity.hasWindowFocus() }
            test.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_DOWN)
            await("D-pad stuck on screen container") { activity.currentFocus?.isAction() == true }
            block(activity)
        } finally {
            test.runOnMainSync { activity.finish() }
            test.waitForIdleSync()
        }
    }

    @Test fun listDialogAndReturn() = runScreen { activity ->
        fun controls() = views(activity.window.decorView)
        test.runOnMainSync {
            controls().first { it.contentDescription == tr("Приложения") && it.isClickable }.performClick()
        }
        await("No accessible application info action") { controls().any { (it.tag as? String)?.startsWith("details:") == true } }
        var original: Any? = null
        test.runOnMainSync {
            val info = controls().first { (it.tag as? String)?.startsWith("details:") == true }
            original = info.tag
            assertTrue(info.requestFocus())
        }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_CENTER)
        await("Card not opened") { !activity.hasWindowFocus() }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        await("Lost app on dismiss") { activity.hasWindowFocus() && activity.currentFocus?.tag == original }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_CENTER)
        await("Card not reopened") { !activity.hasWindowFocus() }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_RIGHT)
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_CENTER)
        await("Diagnostics not reached") { activity.hasWindowFocus() && controls().any { it is TextView && it.text == tr("Приватность") } }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        await("Lost app after returning from diagnostics") { activity.currentFocus?.tag == original }
    }

    @Test fun helpForFirstConnection() = runScreen { activity ->
        fun find(text: String) = views(activity.window.decorView).filterIsInstance<TextView>()
            .firstOrNull { it.isShown && it.text == tr(text) }
        test.runOnMainSync {
            val details = views(activity.window.decorView).first {
                it.isClickable && (it.contentDescription?.startsWith(tr("Диагностика и проверки")) == true ||
                    (it as? TextView)?.text == tr("Диагностика и проверки"))
            }
            details.performClick()
        }
        await("Troubleshooter missing") { find("Что-то не работает?") != null }
        test.runOnMainSync { assertTrue(find("Что-то не работает?")!!.requestFocus()) }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_CENTER)
        await("No problem selection") { find("Видео зависает") != null }
        await("Idle counters should not imply a failed sample") {
            find("Не подключён") != null && find("Нет свежих данных от приложения") == null
        }
        test.runOnMainSync { assertTrue(find("Видео зависает")!!.requestFocus()) }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_CENTER)
        await("Missing first server guidance") {
            find("Добавьте сервер") != null && find("Открыть серверы") != null && find("Запустить проверку") == null
        }
        test.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        await("Back must allow changing the problem") { find("Видео зависает") != null }
        test.runOnMainSync { find("Не работают звонки")!!.performClick() }
        await("No server shortcut") { find("Открыть серверы") != null }
        test.runOnMainSync { find("Открыть серверы")!!.performClick() }
        await("Server shortcut went to the wrong page") { find("Мои устройства") != null }
        assertFalse(TunnelVpnService.active)
    }

    @Test fun rebuiltControlsAndGuidedSetup() = runScreen { activity ->
        fun controls() = views(activity.window.decorView)
        test.runOnMainSync {
            // Simulate only the wizard result. Never submit the connection command.
            val result = MainActivity::class.java.getDeclaredMethod("onActivityResult",
                Int::class.javaPrimitiveType,Int::class.javaPrimitiveType,Intent::class.java)
            result.isAccessible = true
            result.invoke(activity,105,android.app.Activity.RESULT_OK,null)
        }
        await("Missing next step") { controls().filterIsInstance<Button>().any { it.text == tr("Далее к подключению") } }
        test.runOnMainSync {
            val filter = controls().filterIsInstance<Button>().first { it.text == tr("Все приложения") }
            assertTrue(filter.requestFocus())
            val render = MainActivity::class.java.getDeclaredMethod("render",Boolean::class.javaPrimitiveType)
            render.isAccessible = true
            render.invoke(activity,true)
        }
        await("Lost filter after render") { (activity.currentFocus as? Button)?.text == tr("Все приложения") }
    }
}
