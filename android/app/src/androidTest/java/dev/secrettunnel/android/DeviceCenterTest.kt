package dev.secrettunnel.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class DeviceCenterTest {
    @Test fun delegateUsingSeparateMaster() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(ctx.packageName=="dev.secrettunnel.android.protectionlab")
        assumeTrue(InstrumentationRegistry.getArguments().getString("centerLab")=="true")
        val fixture = File(ctx.cacheDir,"route-lab.json")
        val doc = try { JSONObject(fixture.readText()) } finally { fixture.delete() }
        val servers = doc.getJSONArray("servers")
        check(servers.length()==3 && !TunnelVpnService.active)
        repeat(3) {
            val node=servers.getJSONObject(it)
            check(node.getString("host")=="127.0.0.1" && node.getString("user")=="fixture")
        }
        val store = SettingsStore(ctx)
        check(store.servers().none { it.host.isNotBlank() })
        val roots = store.importTransferred(doc,false)
        store.withSshConfig(store.route(roots.first())) { config ->
            val report = ServerApi(NativeBridge).check(config.toString())
            check(report.stage == CoreAgentStage.COMPLETE && !report.installed.isNullOrBlank())
        }
        val session = DeviceAccessSession().apply { serverId=roots.first() }
        check(session.request(ctx,"list").has("invitation_block"))
        session.controls[0]=roots.last()
        val registry=session.request(ctx,"list")
        check(!registry.has("invitation_block") && registry.getJSONObject("dashboard").getString("role")=="master")
        session.registry=registry
        session.beginInvitation()
        session.name="TV"
        val invite=session.request(ctx,"invite")
        val grant=invite.getJSONObject("device")
        val id=grant.getString("id")
        try {
            val center=DeviceCenter.load(ctx)
            val rows=center.accesses.filter { it.id==grant.getString("id") }
            check(rows.any { it.relay } && rows.any { !it.relay && it.route=="forward → exit" })
            // The two old grants migrate on refresh. A fresh third grant is
            // linked during claim, before its profile has ever loaded a list.
            val old=center.cards { "" }.values.single { group -> group.none { it.id==id } }
            check(old.distinctBy { it.id }.size==2)
            val claimed=JSONObject(NativeBridge.transferUnlock(invite.getString("link"),
                invite.getString("code"),false,ctx.noBackupFilesDir.absolutePath))
            check(!claimed.has("error"))
            val cards=DeviceCenter.load(ctx).cards { "legacy-"+it }
            check(cards.keys.single().startsWith("installation:"))
            check(cards.values.single().distinctBy { it.id }.size==3)
            check(cards.values.single().count { it.id==id }==2)
        } finally {
            val reopened=DeviceAccessSession().apply { serverId=roots.first() }
            val current=reopened.request(ctx,"list")
            check(!current.has("invitation_block"))
            reopened.registry=current
            val devices=current.getJSONArray("devices")
            val target=(0 until devices.length()).map { devices.getJSONObject(it) }.single { it.getString("id")==id }
            reopened.confirmation=target
            reopened.request(ctx,if(target.isNull("expires")) "remove" else "revoke")
        }
        val retained=DeviceCenter.load(ctx).cards { "" }.values.single()
        check(retained.none { it.id==id } && retained.distinctBy { it.id }.size==2)
    }
}
