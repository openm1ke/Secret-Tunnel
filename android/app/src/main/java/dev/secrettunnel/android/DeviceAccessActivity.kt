package dev.secrettunnel.android

import android.content.Context
import org.json.JSONObject

// Owner actions have their own non-exported entry point. Incoming links only
// open the untrusted transfer preview and can never select an owner action.
class DeviceAccessActivity : ProfileTransferActivity()

internal class DeviceAccessSession {
    var serverId = ""
    var registry: JSONObject? = null
    var invitation: JSONObject? = null
    var confirmation: JSONObject? = null
    var name = ""
    var tunnel = true
    var files = false

    fun request(context: Context, op: String): JSONObject {
        require(!DeviceKeyVault(context).locked) { tr("Сначала разблокируйте приложение") }
        val store = SettingsStore(context)
        val route = store.route(serverId)
        val request = JSONObject().put("op",op)
        when (op) {
            "invite" -> {
                require(name.isNotBlank() && (tunnel || files)) { tr("Укажите имя до 40 символов и выберите права доступа.") }
                request.put("access",JSONObject().put("name",name.trim()).put("tunnel",tunnel).put("files",files))
            }
            "revoke" -> {
                val row = requireNotNull(confirmation)
                request.put("id",row.getString("id")).put("pending",!row.isNull("expires"))
            }
            "list" -> Unit
            else -> error(tr("Операция недоступна"))
        }
        return store.withSshConfig(route) { config ->
            JSONObject(NativeBridge.deviceAccess(config.toString(),request.toString())).also {
                require(!it.has("error")) { it.getString("error") }
            }
        }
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
