package dev.secrettunnel.android

import org.json.JSONObject

/** Use the existing per-profile Keystore material; never persist an unlock. */
internal object SshKeyAccess {
    private fun checked(raw:String):JSONObject=JSONObject(raw).also {
        require(!it.has("error")) { it.optString("error") }
    }
    fun state(store:SettingsStore):JSONObject {
        NativeBridge.requireAvailable()
        return store.withKeyFile { checked(NativeBridge.keyState(it.absolutePath)) }
    }
    fun unlock(store:SettingsStore,phrase:CharArray):JSONObject = try {
        NativeBridge.requireAvailable()
        store.withKeyFile { checked(NativeBridge.keyUnlock(it.absolutePath,phrase)) }
    } finally { phrase.fill('\u0000') }
    fun forget(fingerprint:String) {
        NativeBridge.requireAvailable()
        checked(NativeBridge.keyForget(fingerprint))
    }
}
