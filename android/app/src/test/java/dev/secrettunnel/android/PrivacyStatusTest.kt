package dev.secrettunnel.android

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class PrivacyStatusTest {
    private val now=1_800_000_000_000L
    private fun status()=JSONObject("""{"running":true,"dns":{"resolver":"9.9.9.9","domains":"selected"},"checks":{"running":false,"report":{"checked_at":1800000000,"tcp":{"status":"passed","ms":21},"udp":{"status":"failed","detail":"fixture UDP timeout"}}},"ssh_security":{"bootstrap_dns":true,"hops":[{"name":"Running exit","trust":"unverified","algorithms":{"cipher":"chacha20-poly1305@openssh.com","kex":"curve25519-sha256","host_key":"ssh-ed25519"}}]},"health":{"heartbeat":"confirmed"}}""")
    private fun model(s:JSONObject=status(),age:Long=0,phase:String="Работает",time:Long=now)=PrivacyStatus.snapshot(s,age,phase,true,1,time,TrafficMeter.Rate(100.0,50.0),300_000)
    @Test fun an_ipc_gap_removes_all_old_success_and_session_metadata() {
        val result=model(age=10_001)
        assertFalse(result.fresh);assertFalse(result.connected)
        val values=result.rows.joinToString { it.value+it.detail }
        assertFalse(values.contains("21 мс"));assertFalse(values.contains("Running exit"))
        assertFalse(values.contains("chacha20"));assertFalse(values.contains("9.9.9.9"))
    }
    @Test fun recovery_phase_does_not_certify_an_old_running_json() {
        val result=model(phase="Переподключение")
        assertFalse(result.connected)
        assertEquals("Нет проверки",result.rows.single{it.id=="probe-tcp"}.value)
        assertFalse(result.rows.joinToString{it.value}.contains("chacha20"))
    }
    @Test fun old_or_future_probe_results_are_not_current_confirmations() {
        for(time in listOf(now+120_001,now-5001))assertEquals("Результат устарел",model(time=time).rows.single{it.id=="probe-tcp"}.value)
        assertEquals("21 мс",model().rows.single{it.id=="probe-tcp"}.value)
        assertTrue(model().rows.single{it.id=="probe-udp"}.caution)
    }
    @Test fun actual_algorithms_do_not_imply_host_trust_and_bootstrap_is_explicit() {
        val result=model()
        val crypto=result.rows.single{it.id=="crypto-0"}
        assertEquals("chacha20-poly1305@openssh.com",crypto.value)
        assertTrue(crypto.caution);assertTrue(crypto.detail.contains("Ключ хоста не проверен"))
        assertTrue(result.rows.single{it.id=="bootstrap"}.caution)
        assertTrue(result.rows.single{it.id=="dns-encryption"}.detail.contains("обычный DNS"))
    }
    @Test fun checking_hides_previous_errors_and_separate_channel_is_independent() {
        val status=status();status.getJSONObject("checks").put("running",true)
        val second=JSONObject(status.getJSONObject("ssh_security").toString())
        second.getJSONArray("hops").getJSONObject(0).getJSONObject("algorithms").put("cipher","aes128-gcm@openssh.com")
        status.put("priority_udp_ssh",JSONObject().put("separate",true).put("security",second))
        val result=model(status)
        assertTrue(result.checking)
        assertEquals("Проверяем…",result.rows.single{it.id=="probe-udp"}.value)
        assertFalse(result.rows.single{it.id=="probe-udp"}.caution)
        assertEquals("aes128-gcm@openssh.com",result.rows.single{it.id=="priority-0"}.value)
    }
}
