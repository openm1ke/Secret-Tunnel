package dev.secrettunnel.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.json.JSONObject
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Opt-in isolated account. No VPN changes or owner credentials on the device. */
@RunWith(AndroidJUnit4::class)
class DeviceRoleLiveTest {
    @Test fun verifyGrant() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val args = InstrumentationRegistry.getArguments()
        assumeTrue(context.packageName == "dev.secrettunnel.android.protectionlab")
        assumeTrue(args.getString("pairLab") == "true")
        val store = SettingsStore(context)
        check(!TunnelVpnService.active)
        val mode = args.getString("stage")
        val invitation = File(context.cacheDir, "role-lab.json")
        if (mode == "activate") {
            check(store.servers().none { it.host.isNotBlank() })
            val data = try { JSONObject(invitation.readText()) } finally { invitation.delete() }
            val link = data.getString("link")
            val code = data.getString("code")
            fun open(preview: Boolean) = JSONObject(NativeBridge.transferUnlock(link, code, preview))
            val preview = open(true)
            val hops = preview.getJSONArray("servers")
            check(hops.length() in 1..4)
            for (i in 0 until hops.length()) {
                check(hops.getJSONObject(i).getString("user").matches(Regex("stp2qa[a-f0-9]{8}")))
            }
            check(preview.getJSONObject("invitation").getBoolean("master"))
            store.importTransferred(open(false), createProxy = true)
        }
        val servers = store.servers().filter { it.host.isNotBlank() }
        val exit = servers.single { s -> servers.none { it.jumpServerId == s.id } }
        check(servers.all { it.user.matches(Regex("stp2qa[a-f0-9]{8}")) })
        val state = DeviceAccessSession().apply { serverId = exit.id }
        if (mode == "blocked") {
            store.withSshConfig(store.route(exit.id)) { config ->
                check(JSONObject(NativeBridge.deviceAccess(config.toString(), """{"op":"list"}""")).has("error"))
                check(!JSONObject(NativeBridge.checkServer(config.toString())).optBoolean("ok"))
            }
            return
        }
        check(mode == "activate" || mode == "resume")
        val list = state.request(context, "list")
        val dash = list.getJSONObject("dashboard")
        check(dash.getString("role") == "master")
        check(!dash.getJSONObject("states").getJSONObject(dash.getString("me")).getBoolean("manageable"))
        state.registry = list
        state.name = "QA participant"
        state.role = "master"
        check(runCatching { state.request(context, "invite") }.isFailure)
        if (servers.size == 1) {
            state.role = "manager"
            val pending = state.request(context, "invite").getJSONObject("device")
            check(pending.getJSONObject("policy").getString("issuer") == dash.getString("me"))
            state.confirmation = pending
            state.request(context, "revoke")
        } else {
            check(list.getJSONObject("invitation_block").getString("reason") == "management")
        }
        store.withSshConfig(store.route(exit.id)) { config ->
            val info = JSONObject(NativeBridge.checkServer(config.toString()))
            check(info.optBoolean("ok") && info.getString("summary").contains("STMUX003"))
        }
    }
}
