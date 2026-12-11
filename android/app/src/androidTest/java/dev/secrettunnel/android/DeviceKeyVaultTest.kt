package dev.secrettunnel.android

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.view.KeyEvent
import android.view.accessibility.AccessibilityNodeInfo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Dedicated disposable emulator only. The PIN is a public QA fixture, never a user's code. */
@RunWith(AndroidJUnit4::class)
class DeviceKeyVaultTest {
    private val instrumentation=InstrumentationRegistry.getInstrumentation()
    private val target get()=instrumentation.targetContext
    private val vault get()=DeviceKeyVault(target)
    private val phrase="  fixture 🔑 phrase  "
    private fun preflight() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("disposable_emulator")=="yes")
        assumeTrue(Build.HARDWARE in setOf("ranchu","goldfish")&&target.packageName.endsWith(".testbuild"))
        assumeTrue(Build.VERSION.SDK_INT>=30&&vault.available())
    }
    private fun await(condition:()->Boolean) {
        val deadline=SystemClock.elapsedRealtime()+15000
        while(!condition()) { if(SystemClock.elapsedRealtime()>=deadline)fail("Device authentication did not reach the expected state");SystemClock.sleep(50) }
    }
    private fun nodes(node:AccessibilityNodeInfo?):Sequence<AccessibilityNodeInfo> = sequence {
        if(node!=null){yield(node);for(i in 0 until node.childCount)yieldAll(nodes(node.getChild(i)))}
    }
    private fun enterPin(value:String) {
        var entry:AccessibilityNodeInfo?=null
        await {
            entry=nodes(instrumentation.uiAutomation.rootInActiveWindow).firstOrNull {
                it.isEditable&&it.packageName?.toString()!=target.packageName
            };entry!=null
        }
        assertTrue(entry!!.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT,Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,value)
        }))
        val now=SystemClock.uptimeMillis()
        instrumentation.uiAutomation.injectInputEvent(KeyEvent(now,now,KeyEvent.ACTION_DOWN,KeyEvent.KEYCODE_ENTER,0),true)
        instrumentation.uiAutomation.injectInputEvent(KeyEvent(now,now,KeyEvent.ACTION_UP,KeyEvent.KEYCODE_ENTER,0),true)
    }
    private fun open(mode:String):Activity=instrumentation.startActivitySync(
        Intent(target,AppUnlockActivity::class.java).putExtra("mode",mode).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    private fun auth(mode:String) {
        val activity=open(mode);enterPin("246810")
        await { activity.isFinishing||activity.isDestroyed }
    }
    private fun importFixture():SettingsStore {
        val name=InstrumentationRegistry.getArguments().getString("key_file")?:error("Disposable key fixture required")
        val file=File(target.filesDir,name)
        require(file.canonicalFile.parentFile==target.filesDir.canonicalFile)
        val bytes=file.readBytes()
        return SettingsStore(target).also { try { it.importKey(bytes) } finally { bytes.fill(0) } }
    }
    private fun cachedKey():org.json.JSONObject {
        val name=InstrumentationRegistry.getArguments().getString("key_file")!!
        return org.json.JSONObject(NativeBridge.keyState(File(target.filesDir,name).absolutePath))
    }
    private fun lockKey(store:SettingsStore) { SshKeyAccess.forget(SshKeyAccess.state(store).getString("fingerprint"));vault.forgetSession();TunnelStartAuthorization.revoke() }

    @Test fun realDeviceRejectsUnauthenticatedVaultUse() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("read_only_device_qa")=="yes")
        assumeTrue(target.packageName.endsWith(".testbuild"))
        assertTrue("Enable protection through the system prompt before this read-only check",vault.enabled)
        assertTrue(vault.locked);assertNull(TunnelStartAuthorization.peek())
        val name=target.getSharedPreferences("device-key-vault",Context.MODE_PRIVATE).getString("key_alias",null)!!
        val key=java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.getKey(name,null) as javax.crypto.SecretKey
        val info=javax.crypto.SecretKeyFactory.getInstance(key.algorithm,"AndroidKeyStore")
            .getKeySpec(key,android.security.keystore.KeyInfo::class.java) as android.security.keystore.KeyInfo
        assertTrue(info.isUserAuthenticationRequired)
        assertTrue("Unexpected timed authentication window",info.userAuthenticationValidityDurationSeconds<=0)
        if(Build.VERSION.SDK_INT>=31)println("Keystore level: "+when(info.securityLevel) {
            android.security.keystore.KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> "trusted_environment"
            android.security.keystore.KeyProperties.SECURITY_LEVEL_STRONGBOX -> "strongbox"
            else -> "software_or_unknown"
        })
        assertTrue("Keystore accepted an operation without a fresh system authentication",
            runCatching { vault.finishUnlock(vault.prepareUnlock()) }.isFailure)
        assertTrue(vault.locked)
        assertTrue(runCatching { SettingsStore(target).decryptKey() }.isFailure)
    }

    @Test fun automaticProtectedAndRecoveryModes() {
        preflight();assertFalse(vault.configured)
        val store=importFixture().apply { fingerprint="SHA256:"+"A".repeat(43) };val saved=store.prefs.all
        val binding=store.credentialBinding()
        val wrong="wrong disposable phrase".toCharArray()
        assertTrue(runCatching { SshKeyAccess.unlock(store,wrong,true) }.isFailure)
        assertTrue(wrong.all { it=='\u0000' });assertFalse(vault.hasPhrase(binding))
        val correct=phrase.toCharArray()
        SshKeyAccess.unlock(store,correct,true)
        assertTrue(correct.all { it=='\u0000' });assertTrue(vault.hasPhrase(binding));assertFalse(vault.enabled)
        var retained:CharArray?=null
        vault.withPhrase(binding) { assertArrayEquals(phrase.toCharArray(),it);retained=it }
        assertTrue(retained!!.all { it=='\u0000' })
        val prefs=target.getSharedPreferences("device-key-vault",Context.MODE_PRIVATE)
        val originalRecord=prefs.getString("phrase.$binding",null)
        assertFalse(prefs.all.values.any { it is String&&(it.contains(phrase)||it.contains("PRIVATE KEY")) })
        prefs.edit().putString("phrase.other:binding",originalRecord).commit()
        assertTrue(runCatching { vault.withPhrase("other:binding") {} }.isFailure)
        prefs.edit().remove("phrase.other:binding").commit()
        lockKey(store);assertEquals(0,SshKeyAccess.restoreSaved(target))
        assertTrue(SshKeyAccess.state(store).getBoolean("unlocked"))
        lockKey(store)
        store.withSshConfig(listOf(SshEndpoint(store.servers().first(),"SHA256:"+"A".repeat(43)))) {
            assertTrue("Server diagnostics did not restore the automatic phrase",SshKeyAccess.state(store).getBoolean("unlocked"))
        }
        auth("enable");assertTrue(vault.enabled)
        assertEquals(originalRecord,prefs.getString("phrase.$binding",null))
        assertTrue(TunnelStartAuthorization.consume(TunnelStartAuthorization.peek()))
        assertFalse(TunnelStartAuthorization.consume(TunnelStartAuthorization.peek()))
        SshKeyAccess.endSession(target)
        assertTrue(vault.locked);assertFalse(cachedKey().getBoolean("unlocked"))
        assertTrue("Protected key bytes were readable without owner auth",runCatching { store.decryptKey() }.isFailure)
        assertTrue(runCatching { vault.finishUnlock(vault.prepareUnlock()) }.isFailure)
        val confirmation=open("connect");enterPin("000000");SystemClock.sleep(800)
        assertTrue(vault.locked);assertNull(TunnelStartAuthorization.peek())
        enterPin("246810");await { confirmation.isFinishing||confirmation.isDestroyed }
        assertTrue(SshKeyAccess.state(store).getBoolean("unlocked"))
        // GUI access stays available, but a forged raw service start must not open SSH or a TUN.
        val main=instrumentation.startActivitySync(Intent(target,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        TunnelStartAuthorization.revoke()
        target.startForegroundService(Intent(target,TunnelVpnService::class.java)
            .setAction(TunnelVpnService.ACTION_CONNECT).putExtra("start_permit","forged"))
        await { TunnelVpnService.phase=="Ошибка"&&!TunnelVpnService.active }
        assertTrue(TunnelVpnService.detail.contains("Подтвердите запуск"))
        assertTrue(vault.locked);assertFalse(cachedKey().getBoolean("unlocked"))
        instrumentation.runOnMainSync { main.finish() }
        await { main.isDestroyed }
        auth("disable");assertFalse(vault.enabled);assertTrue(vault.hasPhrase(binding))
        assertEquals(originalRecord,prefs.getString("phrase.$binding",null))
        lockKey(store);assertEquals(0,SshKeyAccess.restoreSaved(target))
        assertTrue(SshKeyAccess.state(store).getBoolean("unlocked"))
        auth("enable");assertNotNull(TunnelStartAuthorization.peek())
        val cancelled=open("connect")
        await { nodes(instrumentation.uiAutomation.rootInActiveWindow).any { it.isEditable } }
        instrumentation.uiAutomation.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)
        SystemClock.sleep(300)
        assertNull(TunnelStartAuthorization.peek())
        instrumentation.runOnMainSync { cancelled.finish() }
        SshKeyAccess.endSession(target);assertTrue(vault.locked)
        // Simulate loss of this vault's wrapping key; profile credentials remain untouched.
        java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null);deleteEntry(prefs.getString("key_alias",null)!!) }
        assertTrue(runCatching { vault.prepareUnlock() }.isFailure)
        auth("reset");assertTrue(vault.enabled);assertFalse(vault.hasPhrase(binding))
        assertEquals(saved,store.prefs.all)
        SshKeyAccess.unlock(store,phrase.toCharArray(),true)
        assertTrue(vault.hasPhrase(binding))
        auth("disable");assertFalse(vault.enabled)
        assertEquals(saved,store.prefs.all)
    }

    @Test fun prepareForRestart() {
        preflight();assertFalse(vault.enabled)
        val store=SettingsStore(target);assertTrue(store.hasKey())
        SshKeyAccess.unlock(store,phrase.toCharArray(),true)
        auth("enable");assertTrue(vault.enabled)
        assertTrue(vault.hasPhrase(store.credentialBinding()))
    }

    @Test fun enableForAlwaysOnFixture() {
        preflight()
        val store = SettingsStore(target)
        assertTrue(store.hasKey())
        assertTrue(store.packages.isNotEmpty())
        store.protectedPackages = store.packages
        auth("enable")
        assertTrue(vault.enabled)
    }

    @Test fun reopenAfterRestart() {
        preflight();assertTrue(vault.enabled);assertTrue(vault.locked)
        val store=SettingsStore(target)
        assertFalse(cachedKey().getBoolean("unlocked"))
        assertTrue(runCatching { vault.finishUnlock(vault.prepareUnlock()) }.isFailure)
        assertNull(TunnelStartAuthorization.peek())
        assertTrue(runCatching { store.decryptKey() }.isFailure)
        val exportFailure=runCatching { store.transferDocument(listOf(store.servers().first().id)) }.exceptionOrNull()
        assertEquals(tr("Сначала подтвердите доступ к SSH-ключам отпечатком или кодом устройства."),exportFailure?.message)
        auth("connect")
        assertTrue(vault.unlocked&&SshKeyAccess.state(store).getBoolean("unlocked"))
        assertTrue(TunnelStartAuthorization.consume(TunnelStartAuthorization.peek()))
        SshKeyAccess.endSession(target)
        assertTrue(vault.locked);assertNull(TunnelStartAuthorization.peek())
        if(InstrumentationRegistry.getArguments().getString("disable_after")=="yes")auth("disable")
    }

    @Test fun importAfterFreshReinstall() {
        preflight();assertFalse(vault.configured)
        val store=importFixture()
        assertTrue(SshKeyAccess.state(store).getBoolean("encrypted"))
        SshKeyAccess.unlock(store,phrase.toCharArray(),true)
        assertTrue(SshKeyAccess.state(store).getBoolean("unlocked"))
        lockKey(store);assertEquals(0,SshKeyAccess.restoreSaved(target))
        assertTrue(SshKeyAccess.state(store).getBoolean("unlocked"))
    }
}
