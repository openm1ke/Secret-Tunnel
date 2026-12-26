package dev.secrettunnel.android

import android.content.Intent
import android.content.res.Configuration
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class WorkspaceTest {
    private fun views(view: View): List<View> = listOf(view) + if(view is ViewGroup)
        (0 until view.childCount).flatMap { views(view.getChildAt(it)) } else emptyList()

    @Test fun destinationsThemesAndTvFocus() {
        val instrumentation=InstrumentationRegistry.getInstrumentation()
        val context=instrumentation.targetContext
        val tv=(context.resources.configuration.uiMode and Configuration.UI_MODE_TYPE_MASK)==Configuration.UI_MODE_TYPE_TELEVISION
        val store=SettingsStore(context)
        val originalAccent=store.accent
        val activity=instrumentation.startActivitySync(Intent(context,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)) as MainActivity
        fun all()=views(activity.window.decorView)
        fun destination(name:String) {
            instrumentation.runOnMainSync {
                val button=all().last{it.isClickable && it.contentDescription?.toString()==tr(name)}
                assertTrue(button.performClick())
            }
            instrumentation.waitForIdleSync()
        }
        try {
            instrumentation.runOnMainSync {
                assertTrue(all().any{it.contentDescription==tr("Обзор")})
                assertTrue(all().any{it.contentDescription==tr("Файлы")})
                if(tv)assertNotNull(activity.currentFocus)
            }
            destination("Серверы")
            instrumentation.runOnMainSync { assertTrue(all().filterIsInstance<TextView>().any{it.text.toString().contains(tr("Добавить сервер"))}) }
            destination("Ещё");destination("Настройки")
            instrumentation.runOnMainSync { assertTrue(all().filterIsInstance<TextView>().any{it.text.toString().contains(tr("Акцентный цвет"))}) }
            if(tv) {
                instrumentation.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_DOWN)
                instrumentation.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_UP)
                instrumentation.runOnMainSync { assertNotNull(activity.currentFocus) }
            }
            instrumentation.runOnMainSync {
                for(choice in Accent.entries) {
                    store.accent=choice
                    assertEquals(choice,SettingsStore(context).accent)
                    for(dark in listOf(false,true)) {
                        val palette=Palette.forContext(context,dark)
                        assertNotEquals(palette.background,palette.text)
                        assertNotEquals(palette.accent,palette.onAccent)
                    }
                }
            }
        } finally {
            store.accent=originalAccent
            instrumentation.runOnMainSync { activity.finish() }
        }
    }
}
