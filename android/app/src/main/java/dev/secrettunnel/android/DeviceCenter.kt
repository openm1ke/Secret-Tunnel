package dev.secrettunnel.android

import android.content.Context
import org.json.JSONObject

internal fun matchesControl(hop: SshEndpoint, candidate: SshEndpoint): Boolean {
    val a = hop.profile
    val b = candidate.profile
    return a.id != b.id && a.host == b.host && a.port == b.port && a.user == b.user &&
        isTrustedSshPin(hop.fingerprint) && hop.fingerprint == candidate.fingerprint
}

internal data class CenterAccess(
    val profile: String, val route: String, val id: String, val name: String,
    val rights: String, val status: String, val hardware: String, val relay: Boolean,
    val path: List<SshEndpoint>, val target: Pair<String,Int>?, val manageable: Boolean,
    val installation: String = ""
)

// The same account can be listed through several routes. Prefer a path
// corroborated by the relay grants, then a short path with control rights.
internal fun preferredRoutes(rows: List<CenterAccess>): List<CenterAccess> {
    fun SshEndpoint.account() = listOf(fingerprint,profile.user,profile.host,profile.port.toString())
    val byAccount = rows.groupBy { it.id to it.path.last().account() }
    fun score(item:CenterAccess):Int {
        var matches=0
        for ((from,to) in item.path.zipWithNext()) {
            val grants=byAccount[item.id to from.account()].orEmpty()
            if(grants.any { it.target==(to.profile.host to to.profile.port) }) matches++
        }
        return matches*100 + (if(item.manageable) 10 else 0) - item.path.size
    }
    return byAccount.values.map { it.maxBy(::score) }.sortedBy { it.relay }
}

internal class DeviceCenter(val accesses: List<CenterAccess>, val unavailable: List<String>) {
    // Fixed relays inherit their exit's card, never its permissions.
    fun cards(alias: (String) -> String): Map<String,List<CenterAccess>> {
        val keyPattern = Regex("[A-Za-z0-9+/]{43}=")
        val links = accesses.filter { !it.relay && keyPattern.matches(it.installation) }
            .groupBy { it.id }.mapValues { (_, rows) -> rows.map { it.installation }.distinct().singleOrNull() }
        return accesses.groupBy { row ->
            links[row.id]?.let { "installation:$it" }
                ?: alias(row.id).let { if(it.isEmpty()) "id:"+row.id else "alias:$it" }
        }
    }

    companion object {
        fun load(context: Context): DeviceCenter {
            val store = SettingsStore(context)
            val accesses = mutableListOf<CenterAccess>()
            val unavailable = mutableListOf<String>()
            for (profile in store.servers().filter { it.host.isNotBlank() }) {
                check(!DeviceKeyVault(context).locked)
                val path = runCatching { store.route(profile.id) }.getOrNull()
                val route = path?.joinToString(" → ") { it.profile.name } ?: profile.name
                val list = runCatching {
                    val session = DeviceAccessSession().apply { serverId = profile.id }
                    session.request(context,"list")
                }.getOrNull()
                if (list == null || path.isNullOrEmpty()) {
                    unavailable.add(route)
                    continue
                }
                val rows = list.getJSONArray("devices")
                val states = list.optJSONObject("dashboard")?.optJSONObject("states")
                for (i in 0 until rows.length()) {
                    val row = rows.getJSONObject(i)
                    val id = row.getString("id")
                    val policy = row.optJSONObject("policy")
                    val access = row.getJSONObject("access")
                    val online = states?.optJSONObject(id)?.opt("online")
                    val relay = !row.isNull("relay")
                    val status = when {
                        policy?.optBoolean("paused")==true -> tr("Доступ приостановлен")
                        !row.isNull("expires") || !row.isNull("setup_until") ->
                            if (maxOf(row.optLong("expires"),row.optLong("setup_until"))*1000L <= System.currentTimeMillis())
                                tr("Срок истёк") else tr("Ожидает подключения")
                        online == true -> tr("Подключено")
                        online == false -> tr("Нет активных сеансов")
                        else -> tr("Доступ выдан")
                    }
                    val rights = if (relay) tr("Только пересылка")
                        else deviceRole(policy?.optString("role").orEmpty())+" · "+deviceRights(access)
                    accesses.add(CenterAccess(profile.id,route,id,access.getString("name"),rights,
                        status,policy?.optString("hardware").orEmpty(),relay,path,
                        row.optJSONObject("relay")?.let { it.getString("host") to it.getInt("port") },
                        states?.optJSONObject(id)?.optBoolean("manageable")==true,
                        states?.optJSONObject(id)?.optString("installation").orEmpty()))
                }
            }
            return DeviceCenter(preferredRoutes(accesses),unavailable)
        }
    }
}
