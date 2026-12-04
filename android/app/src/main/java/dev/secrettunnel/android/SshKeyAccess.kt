package dev.secrettunnel.android

import org.json.JSONObject

/** Persist a phrase only after a successful SSH unlock, in the opt-in authenticated vault. */
internal object SshKeyAccess {
    private fun checked(raw:String):JSONObject=JSONObject(raw).also {
        require(!it.has("error")) { it.optString("error") }
    }
    fun state(store:SettingsStore):JSONObject {
        NativeBridge.requireAvailable()
        return store.withKeyFile { checked(NativeBridge.keyState(it.absolutePath)) }
    }
    fun unlock(store:SettingsStore,phrase:CharArray,remember:Boolean=false):JSONObject = try {
        NativeBridge.requireAvailable()
        store.withKeyFile { file ->
            val bytes=file.readBytes()
            val binding=try { store.credentialBinding(bytes) } finally { bytes.fill(0) }
            checked(NativeBridge.keyUnlock(file.absolutePath,phrase)).also {
                if(remember) {
                    check(store.credentialBinding()==binding) { tr("SSH-ключ изменился. Повторите разблокировку.") }
                    DeviceKeyVault(store.appContext).remember(binding,phrase)
                }
            }
        }
    } finally { phrase.fill('\u0000') }
    fun forget(fingerprint:String) {
        NativeBridge.requireAvailable()
        checked(NativeBridge.keyForget(fingerprint))
    }
    fun restoreSaved(context:android.content.Context):Int {
        val vault=DeviceKeyVault(context)
        if(!vault.configured)return 0
        if(!vault.enabled&&runCatching { vault.openAutomatic() }.isFailure)return 1
        var failures=0
        SettingsStore(context).servers().take(32).forEach { server ->
            runCatching { restoreProfile(SettingsStore(context,server.id)) }.onFailure { failures++ }
        }
        return failures
    }
    fun restoreProfile(store:SettingsStore) {
        val vault=DeviceKeyVault(store.appContext)
        if(!vault.configured||!store.hasKey()||state(store).optBoolean("unlocked"))return
        val binding=store.credentialBinding()
        if(vault.hasPhrase(binding))vault.withPhrase(binding) { unlock(store,it) }
    }
    fun endSession(context:android.content.Context) {
        TunnelStartAuthorization.revoke()
        val vault=DeviceKeyVault(context)
        if(!vault.enabled)return
        try {
            SettingsStore(context).servers().take(32).forEach { server ->
                runCatching {
                    val scoped=SettingsStore(context,server.id)
                    if(scoped.hasKey())forget(state(scoped).getString("fingerprint"))
                }
            }
        } finally { vault.forgetSession() }
    }
}
