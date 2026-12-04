package dev.secrettunnel.android

import android.app.KeyguardManager
import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONObject
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/** Only the authenticated wrapper may release the vault secret. Never persist an unlocked flag. */
internal class DeviceKeyVault(private val context:Context) {
    private val prefs=context.getSharedPreferences("device-key-vault",Context.MODE_PRIVATE)
    private val sessionId=context.packageName+".device-key-vault.v1"
    private var pendingAlias:String?=null
    private val alias:String get()=prefs.getString("key_alias",null) ?: pendingAlias ?: error("Missing vault key")
    val configured:Boolean get()=prefs.contains("wrapped")
    val enabled:Boolean get()=configured&&prefs.getBoolean("require_auth",true)
    val unlocked:Boolean get()=synchronized(secrets) { secrets.containsKey(sessionId) }
    val locked:Boolean get()=enabled&&!unlocked

    fun available():Boolean = Build.VERSION.SDK_INT>=30 &&
        context.getSystemService(KeyguardManager::class.java).isDeviceSecure &&
        context.getSystemService(BiometricManager::class.java).canAuthenticate(AUTHENTICATORS)==BiometricManager.BIOMETRIC_SUCCESS

    private fun automaticCipher():Pair<String,Cipher> {
        val name=sessionId+"."+java.util.UUID.randomUUID()
        val generator=KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES,"AndroidKeyStore")
        generator.init(KeyGenParameterSpec.Builder(name,KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setKeySize(256).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
        return name to Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE,generator.generateKey()) }
    }

    fun openAutomatic() = synchronized(secrets) {
        check(!enabled) { tr("Сначала разблокируйте приложение") }
        if(unlocked)return@synchronized
        if(configured)finishUnlock(prepareDecrypt())
        else {
            val secret=ByteArray(32).also { SecureRandom().nextBytes(it) }
            try { val(name,cipher)=automaticCipher();commitWrapper(secret,name,cipher,false) }
            finally { secret.fill(0) }
        }
    }

    private fun commitWrapper(secret:ByteArray,name:String,cipher:Cipher,requireAuth:Boolean,reset:Boolean=false) {
        val oldAlias=prefs.getString("key_alias",null)
        val wrapped=cipher.doFinal(secret)
        // Rewrap the same vault secret. Never discard saved phrases when toggling protection.
        val editor=prefs.edit()
        if(reset)prefs.all.keys.filter { it.startsWith("phrase.") }.forEach { editor.remove(it) }
        check(editor.putString("key_alias",name).putString("iv",encode(cipher.iv))
            .putString("wrapped",encode(wrapped)).putBoolean("require_auth",requireAuth).commit()) {
            tr("Не удалось сохранить защищённое хранилище")
        }
        secrets.put(sessionId,secret.copyOf())?.fill(0)
        if(oldAlias!=null&&oldAlias!=name)runCatching { KeyStore.getInstance("AndroidKeyStore").apply { load(null);deleteEntry(oldAlias) } }
    }

    fun prepareEnable():Cipher {
        if(Build.VERSION.SDK_INT<30||!available())error(tr("Для защиты нужен Android 11 или новее и PIN, пароль или графический ключ устройства."))
        check(!enabled) { tr("Защита приложения уже включена") }
        openAutomatic()
        return prepareReset()
    }

    fun prepareReset():Cipher {
        if(Build.VERSION.SDK_INT<30||!available())error(tr("Для защиты нужен Android 11 или новее и PIN, пароль или графический ключ устройства."))
        cancelEnrollment()
        // A cancelled or concurrent enrollment must never replace a committed vault key.
        pendingAlias=sessionId+"."+java.util.UUID.randomUUID()
        val generator=KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES,"AndroidKeyStore")
        generator.init(KeyGenParameterSpec.Builder(checkNotNull(pendingAlias),KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setKeySize(256)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setUserAuthenticationRequired(true)
            .setUserAuthenticationParameters(0,KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
            .setInvalidatedByBiometricEnrollment(false).build())
        return Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE,generator.generateKey()) }
    }

    fun prepareUnlock():Cipher {
        check(enabled) { tr("Защита приложения выключена") }
        return prepareDecrypt()
    }

    private fun prepareDecrypt():Cipher {
        val store=KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val key=store.getKey(alias,null) as? SecretKey ?: error(tr("Защищённое хранилище недоступно. Проверьте блокировку устройства."))
        return Cipher.getInstance("AES/GCM/NoPadding").apply {
            init(Cipher.DECRYPT_MODE,key,GCMParameterSpec(128,decode(prefs.getString("iv",null)!!)))
        }
    }

    fun finishEnable(authenticated:Cipher) = synchronized(secrets) {
        check(!enabled)
        val secret=secrets[sessionId]?.copyOf() ?: error(tr("Сначала разблокируйте приложение"))
        try {
            commitWrapper(secret,checkNotNull(pendingAlias),authenticated,true)
        } finally { secret.fill(0) }
    }

    fun finishReset(authenticated:Cipher) = synchronized(secrets) {
        check(enabled)
        val secret=ByteArray(32).also { SecureRandom().nextBytes(it) }
        try { commitWrapper(secret,checkNotNull(pendingAlias),authenticated,true,true) }
        finally { secret.fill(0) }
    }

    fun resetAutomatic() = synchronized(secrets) {
        check(!enabled)
        val secret=ByteArray(32).also { SecureRandom().nextBytes(it) }
        try { val(name,cipher)=automaticCipher();commitWrapper(secret,name,cipher,false,true) }
        finally { secret.fill(0) }
    }

    fun finishUnlock(authenticated:Cipher) = synchronized(secrets) {
        val secret=authenticated.doFinal(decode(prefs.getString("wrapped",null)!!))
        try {
            check(secret.size==32)
            synchronized(secrets) { secrets.put(sessionId,secret.copyOf())?.fill(0) }
        } finally { secret.fill(0) }
    }

    /** Caller first completes a fresh system authentication, including when already unlocked. */
    fun disable(authenticated:Cipher) = synchronized(secrets) {
        finishUnlock(authenticated)
        val secret=secrets[sessionId]!!.copyOf()
        try { val(name,cipher)=automaticCipher();commitWrapper(secret,name,cipher,false) }
        finally { secret.fill(0) }
    }

    fun cancelEnrollment() = synchronized(secrets) {
        pendingAlias?.let { pending ->
            if(prefs.getString("key_alias",null)!=pending)KeyStore.getInstance("AndroidKeyStore").apply { load(null);deleteEntry(pending) }
        }
        pendingAlias=null
    }

    fun forgetSession() { synchronized(secrets) { secrets.remove(sessionId)?.fill(0) } }

    private fun <T> withSecret(action:(SecretKey)->T):T {
        if(!enabled)openAutomatic()
        val bytes=synchronized(secrets) { secrets[sessionId]?.copyOf() } ?: error(tr("Сначала разблокируйте приложение"))
        try { return action(SecretKeySpec(bytes,"AES")) } finally { bytes.fill(0) }
    }

    fun hasPhrase(binding:String):Boolean=prefs.contains("phrase.$binding")
    fun forgetPhrase(binding:String) {
        check(prefs.edit().remove("phrase.$binding").commit()) { tr("Не удалось сохранить защищённое хранилище") }
    }

    fun remember(binding:String,phrase:CharArray) = withSecret { key ->
        val generation=alias
        // Encode UTF-16 directly: no immutable String copy of the user's passphrase.
        require(phrase.size<=16384)
        val bytes=ByteArray(phrase.size*2)
        phrase.forEachIndexed { index,c -> bytes[index*2]=(c.code ushr 8).toByte();bytes[index*2+1]=c.code.toByte() }
        try {
            val cipher=Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE,key);updateAAD(binding.toByteArray(Charsets.UTF_8)) }
            val record=JSONObject().put("iv",encode(cipher.iv)).put("data",encode(cipher.doFinal(bytes)))
            synchronized(secrets) {
                check(configured&&unlocked&&alias==generation) { tr("Сначала разблокируйте приложение") }
                val editor=prefs.edit()
                val profilePrefix="phrase."+binding.substringBefore(':')+":"
                prefs.all.keys.filter { it.startsWith(profilePrefix) }.forEach { editor.remove(it) }
                require(prefs.all.keys.count { it.startsWith("phrase.")&&!it.startsWith(profilePrefix) }<32)
                check(editor.putString("phrase.$binding",record.toString()).commit()) { tr("Не удалось сохранить защищённое хранилище") }
            }
        } finally { bytes.fill(0) }
    }

    fun <T> withPhrase(binding:String,action:(CharArray)->T):T = withSecret { key ->
        val record=JSONObject(prefs.getString("phrase.$binding",null) ?: error(tr("Парольная фраза не сохранена")))
        val cipher=Cipher.getInstance("AES/GCM/NoPadding").apply {
            init(Cipher.DECRYPT_MODE,key,GCMParameterSpec(128,decode(record.getString("iv"))));updateAAD(binding.toByteArray(Charsets.UTF_8))
        }
        val bytes=cipher.doFinal(decode(record.getString("data")))
        var phrase:CharArray?=null
        try {
            require(bytes.size%2==0&&bytes.size<=32768)
            val chars=CharArray(bytes.size/2) { ((bytes[it*2].toInt().and(255) shl 8) or bytes[it*2+1].toInt().and(255)).toChar() }
            phrase=chars
            action(chars)
        } finally { bytes.fill(0);phrase?.fill('\u0000') }
    }

    companion object {
        const val AUTHENTICATORS=BiometricManager.Authenticators.BIOMETRIC_STRONG or BiometricManager.Authenticators.DEVICE_CREDENTIAL
        private val secrets=mutableMapOf<String,ByteArray>()
        private fun encode(bytes:ByteArray)=Base64.encodeToString(bytes,Base64.NO_WRAP)
        private fun decode(text:String)=Base64.decode(text,Base64.NO_WRAP)
    }
}
