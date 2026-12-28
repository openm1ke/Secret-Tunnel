package dev.secrettunnel.android

import android.content.Intent
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class DeviceControlsTest {
    @Suppress("DEPRECATION")
    @Test fun listAndInvitationAreSeparate() {
        val test=InstrumentationRegistry.getInstrumentation()
        val context=test.targetContext
        assumeTrue(context.packageName.endsWith(".testbuild") && android.os.Build.MODEL.contains("sdk",true))
        val activity=test.startActivitySync(Intent(context,DeviceAccessActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)) as DeviceAccessActivity
        fun views(v:View):List<View> = listOf(v)+if(v is ViewGroup)
            (0 until v.childCount).flatMap { views(v.getChildAt(it)) } else emptyList()
        fun labels()=views(activity.window.decorView).filterIsInstance<TextView>()
        fun click(label:String)=assertTrue(labels().filterIsInstance<Button>().single {it.text.toString()==label}.performClick())
        try {
            test.runOnMainSync {
                val model=activity.onRetainNonConfigurationInstance() as ProfileTransferSession
                val state=requireNotNull(model.devices)
                state.serverId="demo"
                state.registry=JSONObject("""{"owner":true,"dashboard":{"role":"owner","me":"owner","states":{"12345678":{"online":true,"manageable":true,"affected":1}},"events":[]},"devices":[{"id":"12345678","expires":null,"access":{"name":"Android TV","tunnel":true,"files":false},"policy":{"issuer":"owner","role":"manager","revision":0,"hardware":"Android 14 · RAM 4 GiB · FS 32 GB"}}]}""")
                val added=JSONObject(state.registry.toString())
                added.getJSONArray("devices").put(JSONObject("""{"id":"87654321","expires":null,"access":{"name":"Office"}}"""))
                assertEquals(listOf("Office"),state.newActivations(added))
                assertTrue(state.newActivations(requireNotNull(state.registry)).isEmpty())
                model.changed?.invoke()
                assertFalse(labels().any {it is EditText || it.text==tr("Отозвать доступ")})
                assertTrue(labels().filterIsInstance<Button>().single {it.text.contains("Android TV")}.performClick())
                click(tr("Приостановить"))
                assertTrue(labels().any { it.text==tr("Устройства, которые перейдут владельцу: {0}. Их доступ сохранится.",1) })
                click(tr("Назад"))
                click(tr("Добавить устройство"))
                assertFalse(labels().any { it is Button && it.text in setOf(tr("Телевизор"),tr("Компьютер"),tr("Телефон")) })
                assertTrue(labels().any {it.text==tr("Роль")+" · "+tr("Участник")})
                labels().filterIsInstance<EditText>().single().setText("Android TV")
                assertEquals("Android TV",state.name)
                assertTrue(state.tunnel && !state.files)
            }
            test.waitForIdleSync()
            test.runOnMainSync {
                click(tr("Назад"))
                assertTrue(labels().none {it is EditText})
                val state=(activity.onRetainNonConfigurationInstance() as ProfileTransferSession).devices!!
                state.role="master"
                state.files=true
                click(tr("Добавить устройство"))
                assertEquals("guest",state.role)
                assertFalse(state.files)
            }
        } finally { test.runOnMainSync {activity.finish()} }
    }
}
