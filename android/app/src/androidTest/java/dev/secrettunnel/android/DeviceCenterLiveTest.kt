package dev.secrettunnel.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Opt-in disposable servers. Never export the phone's durable credentials. */
@RunWith(AndroidJUnit4::class)
class DeviceCenterLiveTest {
    @Test fun delegateAndRevoke() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        val args = InstrumentationRegistry.getArguments()
        assumeTrue(ctx.packageName == "dev.secrettunnel.android.protectionlab")
        assumeTrue(args.getString("centerLive") == "true")
        val store = SettingsStore(ctx)
        check(!TunnelVpnService.active)
        val stage = args.getString("stage")
        val extended = args.getString("extraNode") == "true"
        val claim = File(ctx.cacheDir,"center-input.json")
        val output = File(ctx.cacheDir,"center-output.json")
        if (stage == "activate") {
            check(store.servers().none { it.host.isNotBlank() })
            val data = try { JSONObject(claim.readText()) } finally { claim.delete() }
            for (name in if (extended) listOf("direct","chain","extra") else listOf("direct","chain")) {
                val item = data.getJSONObject(name)
                fun open(preview: Boolean) = JSONObject(NativeBridge.transferUnlock(
                    item.getString("link"),item.getString("code"),preview,ctx.noBackupFilesDir.absolutePath))
                val preview = open(true)
                check(preview.getJSONObject("invitation").getBoolean("master"))
                val nodes = preview.getJSONArray("servers")
                check(nodes.length() == if (name == "chain") 2 else 1)
                repeat(nodes.length()) {
                    check(nodes.getJSONObject(it).getString("user").matches(Regex("stp2qa[a-f0-9]{8}")))
                }
                store.importTransferred(open(false),false)
            }
        }
        val servers = store.servers().filter { it.host.isNotBlank() }
        check(servers.size == (if (extended) 4 else 3) && servers.all { it.user.matches(Regex("stp2qa[a-f0-9]{8}")) })
        val exit = servers.single { it.jumpServerId != null }
        val direct = servers.single { it.id != exit.id && it.id != exit.jumpServerId && (!extended || it.host != "127.0.0.1") }
        val session = DeviceAccessSession().apply { serverId=exit.id }
        if (stage == "activate") {
            check(session.request(ctx,"list").has("invitation_block"))
            session.controls[0] = direct.id
        }
        val registry = session.request(ctx,"list")
        check(registry.getJSONObject("dashboard").getString("role")=="master")
        if (stage == "blocked") {
            check(registry.has("invitation_block"))
            return
        }
        check(!registry.has("invitation_block"))
        session.registry = registry
        if (stage == "activate") {
            session.beginInvitation()
            session.name="QA TV"
            session.role="master"
            check(runCatching { session.request(ctx,"invite") }.isFailure)
            session.role="guest"
            val grant=session.request(ctx,"invite")
            output.writeText(JSONObject().put("link",grant.getString("link"))
                .put("code",grant.getString("code")).put("id",grant.getJSONObject("device").getString("id")).toString())
            return
        }
        val id = args.getString("grant")!!
        check(id.matches(Regex("[a-f0-9]{32}")))
        val center = DeviceCenter.load(ctx)
        if (extended) {
            // Three master grants on the phone and two independent guest grants
            // on a second installation. A local alias must not split either.
            val cards = center.cards { "local-$it" }
            check(center.unavailable.isEmpty() && cards.size == 2)
            check(cards.keys.all { it.startsWith("installation:") })
            val own = registry.getJSONObject("dashboard").getString("me")
            val phone = cards.values.single { group -> group.any { it.id == own } }
            check(phone.distinctBy { it.id }.size == 3 && phone.none { it.id == id })
            val guest = cards.values.single { group -> group.none { it.id == own } }
            check(guest.distinctBy { it.id }.size == if (stage == "removed") 1 else 2)
        }
        val entries = center.accesses.filter { it.id==id }
        if(stage=="removed") {
            check(entries.isEmpty() && center.unavailable.isEmpty())
            return
        }
        check(entries.size==2 && entries.any { it.relay } && entries.any { !it.relay })
        val rows=registry.getJSONArray("devices")
        session.confirmation=(0 until rows.length()).map { rows.getJSONObject(it) }.single { it.getString("id")==id }
        check(session.confirmation!!.getJSONObject("access").getString("name")=="QA TV")
        when(stage) {
            "pause","resume" -> {
                check(session.confirmation!!.getJSONObject("policy").getBoolean("paused")==(stage=="resume"))
                session.request(ctx,"change")
            }
            "revoke" -> session.request(ctx,"remove")
            else -> error("Invalid stage")
        }
    }
}
