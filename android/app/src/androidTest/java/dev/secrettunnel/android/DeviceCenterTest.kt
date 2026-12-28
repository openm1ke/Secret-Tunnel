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
        val session = DeviceAccessSession().apply { serverId=roots.first() }
        check(session.request(ctx,"list").has("invitation_block"))
        session.controls[0]=roots.last()
        val registry=session.request(ctx,"list")
        check(!registry.has("invitation_block") && registry.getJSONObject("dashboard").getString("role")=="master")
        session.registry=registry
        session.beginInvitation()
        session.name="TV"
        val grant=session.request(ctx,"invite").getJSONObject("device")
        try {
            val center=DeviceCenter.load(ctx)
            val rows=center.accesses.filter { it.id==grant.getString("id") }
            check(rows.any { it.relay } && rows.any { !it.relay && it.route=="forward → exit" })
        } finally {
            val reopened=DeviceAccessSession().apply { serverId=roots.first() }
            check(!reopened.request(ctx,"list").has("invitation_block"))
            reopened.confirmation=grant
            reopened.request(ctx,"revoke")
        }
        check(DeviceCenter.load(ctx).accesses.none { it.id==grant.getString("id") })
    }
}
