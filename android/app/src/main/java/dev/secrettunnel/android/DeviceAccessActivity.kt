package dev.secrettunnel.android

import android.content.Context
import org.json.JSONObject

// Owner actions have their own non-exported entry point. Incoming links only
// open the untrusted transfer preview and can never select an owner action.
class DeviceAccessActivity : ProfileTransferActivity()

internal class DeviceAccessSession {
    var serverId = ""
    val controls = mutableMapOf<Int,String>()
    var center: DeviceCenter? = null
    var expandedGroup = ""
    var editingGroup = ""
    var groupName = ""

    var registry: JSONObject? = null
    var invitation: JSONObject? = null
    var confirmation: JSONObject? = null
    var adding=false
    var expanded=""
    var role = "guest"
    var keepTunnel = false
    var operation = "revoke"
    var history = false
    var name = ""
    var tunnel = true
    var files = false

    fun beginInvitation() {
        val list=requireNotNull(registry)
        val dash=list.optJSONObject("dashboard")
        val own = if(dash?.optString("role")=="manager"){
            val rows=list.getJSONArray("devices")
            (0 until rows.length()).map { rows.getJSONObject(it) }
                .first { it.getString("id")==dash.getString("me") }.getJSONObject("access")
        } else null
        tunnel=own?.getBoolean("tunnel") ?: true
        files=!tunnel && own?.getBoolean("files")==true
        role="guest"
        adding=true
    }

    fun newActivations(next:JSONObject):List<String>{
        fun active(list:JSONObject):Map<String,String>{
            val rows=list.getJSONArray("devices")
            return (0 until rows.length()).map {rows.getJSONObject(it)}
                .filter { it.isNull("expires") && it.isNull("setup_until") && it.isNull("relay") }
                .associate { it.getString("id") to it.getJSONObject("access").getString("name") }
        }
        val before=registry ?: return emptyList()
        if(!next.optBoolean("owner"))return emptyList()
        return (active(next)-active(before).keys).values.toList()
    }

    fun request(context: Context, op: String): JSONObject {
        require(!DeviceKeyVault(context).locked) { tr("Сначала разблокируйте приложение") }
        val store = SettingsStore(context)
        val route = store.route(serverId)
        val request = JSONObject().put("op",op)
        when (op) {
            "invite" -> {
                require(name.isNotBlank() && (tunnel || files)) { tr("Укажите имя до 40 символов и выберите права доступа.") }
                if (registry?.has("dashboard")==true) request.put("role",role)
                request.put("access",JSONObject().put("name",name.trim()).put("tunnel",tunnel).put("files",files))
            }
            "limit" -> {
                val row=requireNotNull(confirmation)
                request.put("id",row.getString("id")).put("tunnel",keepTunnel)
                    .put("revision",row.optJSONObject("policy")?.getLong("revision") ?: 0L)
            }
            "change", "remove" -> {
                val row = requireNotNull(confirmation)
                val id = row.getString("id")
                val policy = row.optJSONObject("policy")
                request.put("id",id).put("revision",policy?.getLong("revision") ?: 0L)
                    .put("affected",requireNotNull(registry).getJSONObject("dashboard").getJSONObject("states").getJSONObject(id).getInt("affected"))
                if(op=="change") request.put("paused",policy?.optBoolean("paused")!=true)
            }
            "revoke" -> {
                val row = requireNotNull(confirmation)
                request.put("id",row.getString("id")).put("pending",!row.isNull("expires"))
            }
            "list" -> Unit
            else -> error(tr("Операция недоступна"))
        }
        // Save profile IDs only. Revalidate the server, account and pin on
        // every call, even if an existing profile was edited in place.
        fun preference(index: Int) = "device-control.$serverId.$index"
        val selected = mutableMapOf<Int,SshEndpoint>()
        for ((index,hop) in route.dropLast(1).withIndex()) {
            val id = controls[index] ?: store.prefs.getString(preference(index),null) ?: continue
            val profile = store.server(id) ?: continue
            val candidate = SshEndpoint(profile,SettingsStore(context,id).fingerprint)
            if (matchesControl(hop,candidate)) selected[index]=candidate
        }
        val result = store.withSshConfig(route, controls=selected) { config ->
            JSONObject(NativeBridge.deviceAccess(config.toString(),request.toString(),context.noBackupFilesDir.absolutePath)).also {
                require(!it.has("error")) { it.getString("error") }
            }
        }
        if (op=="list" && result.optJSONObject("dashboard")?.optString("role")=="master") {
            val block = result.optJSONObject("invitation_block")
            val verified = block?.optInt("hop")?.minus(1) ?: route.lastIndex
            for ((index,key) in selected) {
                if (index < verified && controls[index]==key.profile.id) {
                    store.prefs.edit().putString(preference(index),key.profile.id).apply()
                } else if (index==verified && block?.optString("reason")=="management") {
                    controls.remove(index)
                    store.prefs.edit().remove(preference(index)).apply()
                }
            }
        }
        return result
    }
}

internal fun deviceRights(access: JSONObject): String = listOfNotNull(
    tr("Туннель").takeIf { access.getBoolean("tunnel") },
    tr("Файлы").takeIf { access.getBoolean("files") }
).joinToString(" · ")

internal fun validDeviceName(raw:String):Boolean {
    val value = raw.trim()
    return value.codePointCount(0,value.length) in 1..40 &&
        value.matches(Regex("""[\p{L}\p{N} ._()\-]+"""))
}

internal fun invitationRestriction(block: JSONObject): String {
    val hop = block.getInt("hop")
    return if (block.optString("reason") == "management")
        tr("Сервер №{0} в цепочке не разрешил создать приглашение. Ключ только для пересылки подходит для туннеля. Для приглашения выберите профиль владельца и проверьте версию агента.", hop)
    else tr("Не удалось проверить сервер №{0} в цепочке. Проверьте соединение и обновите список.", hop)
}

internal fun deviceRole(role:String):String = when(role) {
    "owner" -> tr("Главный владелец")
    "master" -> tr("Мастер")
    "manager" -> tr("Организатор")
    else -> tr("Участник")
}

internal fun deviceEvent(action:String):String = when(action) {
    "invite" -> tr("Приглашение создано")
    "files" -> tr("Только файлы")
    "tunnel" -> tr("Только туннель")
    "activate" -> tr("Активация")
    "pause" -> tr("Приостановка")
    "resume" -> tr("Возобновление")
    "cancel" -> tr("Приглашение отменено")
    "revoke" -> tr("Доступ отозван")
    else -> tr("История доступа")
}
