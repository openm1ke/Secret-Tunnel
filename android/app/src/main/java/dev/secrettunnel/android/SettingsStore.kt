package dev.secrettunnel.android

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import java.security.KeyStore

data class ServerProfile(val id:String, val name:String, val host:String, val port:Int, val user:String,
    val jumpServerId:String?=null)
data class SshEndpoint(val profile: ServerProfile, val fingerprint: String)

internal fun resolveServerRoute(id: String, servers: List<ServerProfile>): List<ServerProfile> {
    val byId = servers.associateBy { it.id }
    val route = mutableListOf<ServerProfile>()
    val visited = mutableSetOf<String>()
    var next: String? = id
    while (next != null) {
        require(visited.add(next)) { "В цепочке SSH обнаружен цикл" }
        require(route.size < 4) { "В цепочке допустимо до трёх промежуточных серверов" }
        val server = byId[next] ?: error("Промежуточный SSH-сервер не найден")
        route.add(server)
        next = server.jumpServerId
    }
    return route.reversed()
}
data class UdpWindow(val kib: Int, val slots: Int) {
    init {
        require(kib in 64..1024) { "Размер окна UDP должен быть от 64 до 1024 КиБ" }
        require(slots in 4..512) { "Число слотов UDP должно быть от 4 до 512" }
    }

    fun toJson(): JSONObject = JSONObject().put("bytes", kib * 1024).put("slots", slots)

    companion object {
        fun fromJson(value: JSONObject): UdpWindow {
            val bytes = value.getInt("bytes")
            require(bytes % 1024 == 0) { "Размер окна UDP должен быть кратен 1 КиБ" }
            return UdpWindow(bytes / 1024, value.getInt("slots"))
        }
    }
}
data class SshSettings(
    val cipher: String = "auto",
    val smallQueue: Boolean = false,
    val qos: String = "throughput",
    val priorityUdpSsh: Boolean = false,
) {
    init {
        require(cipher in listOf("auto","aes128_gcm","chacha20_poly1305")) { "Неизвестный шифр SSH" }
        require(qos in listOf("balanced","voice","throughput")) { "Неизвестный профиль трафика" }
    }
    fun toJson():JSONObject=JSONObject().put("cipher",cipher).put("smallQueue",smallQueue).put("qos",qos)
        .put("priorityUdpSsh", priorityUdpSsh)
    fun toNativeJson():JSONObject=JSONObject().put("cipher",cipher)
        .put("channel_buffer_messages",if(smallQueue)8 else 32)
        .put("channel_receive_window_bytes",if(smallQueue)1024*1024 else 4*1024*1024)
        .put("tcp_interactive_bytes", when (qos) {
            "voice" -> 64 * 1024
            "balanced" -> 96 * 1024
            else -> JSONObject.NULL
        })
    companion object {
        fun fromJson(value: JSONObject) = SshSettings(
            value.optString("cipher", "auto"), value.optBoolean("smallQueue", false),
            value.optString("qos", "throughput"), value.optBoolean("priorityUdpSsh", false),
        )
    }
}

/** Settings for every connection, as on the desktop's «Для опытных: встроенный SSH». */
data class Tuning(val ssh: SshSettings = SshSettings(), val udpReceive: UdpWindow? = null, val udpAgentReceive: UdpWindow? = null) {
    fun toJson(): JSONObject = JSONObject().put("ssh", ssh.toJson()).put("udpReceive", udpReceive?.toJson() ?: JSONObject.NULL)
        .put("udpAgentReceive", udpAgentReceive?.toJson() ?: JSONObject.NULL)
    companion object {
        fun fromJson(o: JSONObject) = Tuning(o.optJSONObject("ssh")?.let { SshSettings.fromJson(it) } ?: SshSettings(),
            o.optJSONObject("udpReceive")?.let { UdpWindow.fromJson(it) }, o.optJSONObject("udpAgentReceive")?.let { UdpWindow.fromJson(it) })
    }
}

data class ProxyProfile(val id:String, val name:String, val serverId:String, val port:Int,
    val udpReceive:UdpWindow?=null, val udpAgentReceive:UdpWindow?=null, val ssh:SshSettings=SshSettings())
data class TunnelSession(val route:List<SshEndpoint>, val socksPort:Int, val packages:Set<String>,
    val udpReceive:UdpWindow?, val udpAgentReceive:UdpWindow?, val ssh:SshSettings,
    val priorityUdpPackages:Set<String> = emptySet(),
    val gamePackages:Set<String> = emptySet(),
    val protectedPackages:Set<String> = emptySet(),
    val backupRoute:List<SshEndpoint>? = null, val dnsResolver:String = DEFAULT_DNS_RESOLVER, val dnsDomainsSelected:Boolean = false, val dnsTlsName:String = "", val dnsTlsPort:Int = 853)

internal fun isTrustedSshPin(value: String) = Regex("SHA256:[A-Za-z0-9+/]{43}").matches(value)

class SettingsStore(private val context:Context, private val profileId:String?=null) {
    internal val appContext:Context get()=context
    val prefs = context.getSharedPreferences("tunnel", Context.MODE_PRIVATE)
    init { migrate() }
    private fun migrate() = synchronized(SettingsStore::class.java) {
        if(!prefs.contains("profile_schema")) {
            val id="legacy"
            val editor=prefs.edit()
            for(field in listOf("host","user","fingerprint","key_iv","key_cipher"))
                if(prefs.contains(field)) editor.putString("server.$id.$field",prefs.getString(field,""))
            editor.putInt("server.$id.port",prefs.getInt("port",22))
                .putString("server.$id.name","Основной сервер")
                .putString("server_ids",org.json.JSONArray().put(id).toString())
                .putString("proxy_profiles",org.json.JSONArray().put(org.json.JSONObject()
                    .put("id","local").put("name","Основной прокси").put("serverId",id).put("port",1080)).toString())
                .putString("active_proxy","local").putInt("profile_schema",1)
            // Transfer encrypted blobs verbatim under the same Keystore master key.
            for(field in listOf("host","port","user","fingerprint","key_iv","key_cipher")) editor.remove(field)
            check(editor.commit()) {"Не удалось перенести настройки"}
        }
        if(!prefs.contains("tuning")) {
            // These lived in each proxy profile; the active one's become everyone's.
            val proxy=proxies().let{all->all.firstOrNull{it.id==prefs.getString("active_proxy","")}?:all.firstOrNull()}
            val tuning=Tuning(proxy?.ssh?:SshSettings(),proxy?.udpReceive,proxy?.udpAgentReceive)
            check(prefs.edit().putString("tuning",tuning.toJson().toString()).commit()) {"Не удалось перенести настройки"}
        }
    }
    var dnsResolver:String
        get() = prefs.getString("dns_resolver",DEFAULT_DNS_RESOLVER)!!
        set(value) { val normalized=normalizeDnsResolver(value);check(prefs.edit().putString("dns_resolver",normalized).commit()) {"Не удалось сохранить настройки"} }
    fun applyDnsPreset(resolver:String) {
        val policy=dnsPresetPolicy(resolver,dnsDomainsSelected,dnsTlsName.isNotBlank())
        // Persist the resolver and its security policy together, before a new VPN can read them.
        check(prefs.edit().putString("dns_resolver",policy.getString("resolver"))
            .putBoolean("dns_domains_selected",policy.getString("domains")=="selected")
            .putString("dns_tls_name",policy.optJSONObject("tls")?.getString("server_name").orEmpty())
            .putInt("dns_tls_port",853).commit()) {"Не удалось сохранить настройки"}
    }
    var dnsDomainsSelected:Boolean get()=dnsTlsName.isNotBlank() || prefs.getBoolean("dns_domains_selected",false)
        set(value){check(prefs.edit().putBoolean("dns_domains_selected",value).commit()) {"Не удалось сохранить настройки"}}
    val dnsTlsName:String get()=prefs.getString("dns_tls_name","").orEmpty()
    val dnsTlsPort:Int get()=prefs.getInt("dns_tls_port",853)
    fun setDnsTls(name:String,port:Int=853) {
        if(name.isNotEmpty())validateDnsTls(name,port)
        check(prefs.edit().putString("dns_tls_name",name).putInt("dns_tls_port",port).apply {if(name.isNotEmpty())putBoolean("dns_domains_selected",true)}.commit()) {"Не удалось сохранить настройки"}
    }
    var tuning:Tuning get()=runCatching{Tuning.fromJson(JSONObject(prefs.getString("tuning","{}")!!))}.getOrDefault(Tuning())
        set(v){check(prefs.edit().putString("tuning",v.toJson().toString()).commit()){"Не удалось сохранить настройки"}}
    /** IP addresses stay hidden until the eye is pressed, like on the desktop. */
    var hideSensitive:Boolean get()=prefs.getBoolean("hide_sensitive",true);set(v){prefs.edit().putBoolean("hide_sensitive",v).apply()}
    /** After connecting, ask through the tunnel where it comes out: exit IP and country. */
    var verifyProxy:Boolean get()=prefs.getBoolean("verify_proxy",true);set(v){prefs.edit().putBoolean("verify_proxy",v).apply()}
    internal var accent: Accent
        get() = Accent.entries.firstOrNull { it.name == prefs.getString("accent", null) } ?: Accent.BLUE
        set(value) { prefs.edit().putString("accent", value.name).apply() }

    internal var appearance: Appearance
        get() = Appearance.entries.firstOrNull { it.name == prefs.getString("appearance", null) } ?: Appearance.SYSTEM
        set(value) { prefs.edit().putString("appearance", value.name).apply() }

    var checkUpdates: Boolean
        get() = prefs.getBoolean("check_updates", true)
        set(value) { prefs.edit().putBoolean("check_updates", value).apply() }
    private fun ids():List<String> {val a=org.json.JSONArray(prefs.getString("server_ids","[]"));return (0 until a.length()).map{a.getString(it)}}
    private fun currentId()=profileId ?: activeProxy?.serverId ?: ids().firstOrNull().orEmpty()
    private fun scoped(field:String)="server.${currentId()}.$field"
    private fun value(field:String,default:String="")=prefs.getString(scoped(field),default)!!
    private fun put(field:String,value:String) {prefs.edit().putString(scoped(field),value).apply()}
    var host:String get()=value("host");set(v){put("host",v)}
    var port:Int get()=prefs.getInt(scoped("port"),22);set(v){prefs.edit().putInt(scoped("port"),v).apply()}
    var user:String get()=value("user");set(v){put("user",v)}
    var fingerprint:String get()=value("fingerprint");set(v){put("fingerprint",v)}
    var packages:Set<String> get()=prefs.getStringSet("packages",emptySet())!!.toSet();set(v){prefs.edit().putStringSet("packages",v.toSet()).apply()}
    var protectedPackages: Set<String>
        get() = prefs.getStringSet("protected_packages", emptySet())!!.toSet()
        set(value) { prefs.edit().putStringSet("protected_packages", value.toSet()).apply() }
    var gamePackages: Set<String>
        get() = prefs.getStringSet("game_packages", emptySet())!!.toSet()
        set(value) { prefs.edit().putStringSet("game_packages", value.toSet()).apply() }
    var priorityUdpPackages: Set<String>
        get() = prefs.getStringSet("priority_udp_packages", emptySet())!!.toSet()
        set(value) { prefs.edit().putStringSet("priority_udp_packages", value.toSet()).apply() }
    var activeProxyId:String get()=prefs.getString("active_proxy","")!!;set(v){require(proxies().any{it.id==v});prefs.edit().putString("active_proxy",v).apply()}
    var backupServerId:String? get()=prefs.getString("backup_server_id",null)
        set(value){require(value==null||server(value)!=null){"Резервный сервер не найден"};check(prefs.edit().putString("backup_server_id",value).commit()){"Не удалось сохранить настройки"}}
    val activeProxy:ProxyProfile? get()=proxies().firstOrNull{it.id==prefs.getString("active_proxy","")}
    fun servers():List<ServerProfile> = ids().map { id ->
        val prefix="server.$id."
        ServerProfile(id,prefs.getString(prefix+"name","")!!,prefs.getString(prefix+"host","")!!,
            prefs.getInt(prefix+"port",22),prefs.getString(prefix+"user","")!!,
            prefs.getString(prefix+"jumpServerId",null))
    }
    fun server(id:String)=servers().firstOrNull{it.id==id}
    fun route(id: String): List<SshEndpoint> = resolveServerRoute(id, servers()).map {
        SshEndpoint(it, SettingsStore(context, it.id).fingerprint)
    }

    fun <T> withSshConfig(route: List<SshEndpoint>, includeTargetKey: Boolean = true, controls: Map<Int,SshEndpoint> = emptyMap(), action: (JSONObject) -> T): T {
        val files = mutableListOf<File>()
        fun encode(endpoint: SshEndpoint, withKey: Boolean): JSONObject {
            val server = endpoint.profile
            val config = JSONObject().put("name", server.name).put("host", server.host).put("port", server.port)
                .put("user", server.user).put("host_key_sha256", endpoint.fingerprint)
            if (withKey) {
                require(endpoint.fingerprint.matches(Regex("SHA256:[A-Za-z0-9+/]{43}"))) {
                    "Подтвердите отпечаток сервера «${server.name}»"
                }
                val store = SettingsStore(context, server.id)
                require(store.hasKey()) { "Добавьте SSH-ключ для сервера «${server.name}»" }
                if(!DeviceKeyVault(context).enabled)runCatching { SshKeyAccess.restoreProfile(store) }
                val file = File.createTempFile("ssh-route-", ".runtime", context.cacheDir)
                files.add(file)
                val bytes = store.decryptKey()
                try { file.writeBytes(bytes) } finally { bytes.fill(0) }
                config.put("key_path", file.absolutePath)
            }
            return config
        }
        try {
            val hops = JSONArray(route.dropLast(1).map { encode(it, true) })
            val target = encode(route.last(), includeTargetKey)
            if (controls.isNotEmpty()) {
                val keys = JSONArray()
                route.dropLast(1).forEachIndexed { index, hop ->
                    val master = controls[index]
                    if (master != null) require(matchesControl(hop, master))
                    keys.put(master?.let { encode(it, true) } ?: JSONObject.NULL)
                }
                target.put("relay_controls",keys)
            }
            return action(target.put("ssh_jumps", hops).put("dns",dnsPolicyJson(dnsResolver,dnsDomainsSelected,dnsTlsName,dnsTlsPort)))
        } finally {
            files.forEach { it.delete() }
        }
    }
    fun proxies():List<ProxyProfile> {
        val a=org.json.JSONArray(prefs.getString("proxy_profiles","[]"))
        return (0 until a.length()).map {
            val o = a.getJSONObject(it)
            ProxyProfile(o.getString("id"), o.getString("name"), o.getString("serverId"), o.getInt("port"),
                o.optJSONObject("udpReceive")?.let { UdpWindow.fromJson(it) },
                o.optJSONObject("udpAgentReceive")?.let { UdpWindow.fromJson(it) },
                o.optJSONObject("ssh")?.let { SshSettings.fromJson(it) }?:SshSettings())
        }
    }
    fun saveServer(profile:ServerProfile):Unit = synchronized(SettingsStore::class.java) {
        require(profile.name.isNotBlank()&&profile.name.length<=64){"Укажите название до 64 символов"}
        require(profile.host.isNotBlank()&&!Regex("[\\s/@?#]").containsMatchIn(profile.host)){"Укажите имя хоста или IP без схемы и пробелов"}
        require(profile.port in 1..65535){"SSH-порт должен быть от 1 до 65535"}
        require(profile.user.isNotBlank()&&!profile.user.any{it.isWhitespace()}){"Укажите SSH-пользователя без пробелов"}
        val profiles = servers().filterNot { it.id == profile.id } + profile
        profiles.forEach { resolveServerRoute(it.id, profiles) }
        val previous=server(profile.id);val prefix="server.${profile.id}."
        val editor=prefs.edit().putString(prefix+"name",profile.name).putString(prefix+"host",profile.host)
            .putInt(prefix+"port",profile.port).putString(prefix+"user",profile.user)
            .putString(prefix+"jumpServerId",profile.jumpServerId)
            .putString("server_ids",org.json.JSONArray((ids()+profile.id).distinct()).toString())
        if(previous==null||previous.host!=profile.host||previous.port!=profile.port) editor.remove(prefix+"fingerprint")
        check(editor.commit()) {"Не удалось сохранить сервер"}
    }
    private fun writeProxies(items:List<ProxyProfile>) {
        val a=org.json.JSONArray()
        items.forEach {
            a.put(JSONObject().put("id", it.id).put("name", it.name).put("serverId", it.serverId)
                .put("port", it.port).put("udpReceive", it.udpReceive?.toJson())
                .put("udpAgentReceive", it.udpAgentReceive?.toJson()).put("ssh",it.ssh.toJson()))
        }
        check(prefs.edit().putString("proxy_profiles",a.toString()).commit()) {"Не удалось сохранить прокси"}
    }
    fun saveProxy(profile:ProxyProfile):Unit = synchronized(SettingsStore::class.java) {
        require(profile.name.isNotBlank()&&profile.name.length<=64){"Укажите название до 64 символов"}
        require(profile.port in 1024..65535){"Локальный порт должен быть от 1024 до 65535"}
        require(server(profile.serverId)!=null){"Выберите существующий сервер"}
        writeProxies(proxies().filterNot{it.id==profile.id}+profile)
        if(activeProxy==null) activeProxyId=profile.id
    }
    fun deleteProxy(id:String):Unit = synchronized(SettingsStore::class.java) {
        val remaining=proxies().filterNot{it.id==id};writeProxies(remaining)
        if(activeProxy==null) prefs.edit().putString("active_proxy",remaining.firstOrNull()?.id.orEmpty()).apply()
    }
    fun deleteServer(id:String):Unit = synchronized(SettingsStore::class.java) {
        require(backupServerId!=id) {"Сервер используется как резервный. Сначала измените резервный маршрут."}
        require(proxies().none{it.serverId==id}) {"Сервер используется в прокси. Сначала измените или удалите этот прокси."}
        require(servers().none { it.jumpServerId == id }) { "Сервер используется в цепочке SSH. Сначала измените её." }
        val editor=prefs.edit().putString("server_ids",org.json.JSONArray(ids().filterNot{it==id}).toString())
        prefs.all.keys.filter{it.startsWith("server.$id.")}.forEach{editor.remove(it)}
        check(editor.commit()) {"Не удалось удалить сервер"}
    }
    fun snapshot():TunnelSession {
        val proxy=activeProxy ?: error("Выберите прокси")
        val route = route(proxy.serverId)
        route.forEach { endpoint ->
            val server = endpoint.profile
            require(server.host.isNotBlank() && server.user.isNotBlank()) { "Настройте сервер «${server.name}»" }
            require(SettingsStore(context, server.id).hasKey()) { "Добавьте SSH-ключ для сервера «${server.name}»" }
        }
        val backup=backupServerId?.let { id ->
            require(id!=proxy.serverId){"Основной и резервный сервер должны различаться"}
            route(id).also { candidates->candidates.forEach { endpoint->
                require(isTrustedSshPin(endpoint.fingerprint)){"Подтвердите отпечаток сервера «${endpoint.profile.name}»"}
                require(SettingsStore(context,endpoint.profile.id).hasKey()){"Добавьте SSH-ключ для сервера «${endpoint.profile.name}»"}
            }}
        }
        val selected = packages
        require(selected.isNotEmpty()) {"Выберите приложения"}
        val tuning=tuning
        return TunnelSession(route,proxy.port,selected,tuning.udpReceive,tuning.udpAgentReceive,tuning.ssh,
            priorityUdpPackages = priorityUdpPackages.intersect(selected),
            gamePackages = gamePackages.intersect(selected),
            protectedPackages = protectedPackages.intersect(selected), backupRoute = backup, dnsResolver=normalizeDnsResolver(dnsResolver), dnsDomainsSelected=dnsDomainsSelected, dnsTlsName=dnsTlsName, dnsTlsPort=dnsTlsPort)
    }
    fun hasKey()=prefs.contains(scoped("key_cipher"))
    private fun key(): SecretKey {
        return synchronized(SettingsStore::class.java) {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey("secret-tunnel-key", null) as? SecretKey) ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(KeyGenParameterSpec.Builder("secret-tunnel-key", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
            generateKey()
        }
        }
    }
    fun importKey(bytes: ByteArray) {
        require(bytes.size in 1..1_048_576) { "Ключ слишком большой или пустой" }
        val text = bytes.toString(Charsets.UTF_8)
        require(text.contains("PRIVATE KEY-----")) { "Ожидался приватный SSH-ключ в формате OpenSSH/PEM" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        prefs.edit().putString(scoped("key_iv"), Base64.encodeToString(cipher.iv, Base64.NO_WRAP))
            .putString(scoped("key_cipher"), Base64.encodeToString(cipher.doFinal(bytes), Base64.NO_WRAP)).apply()
    }
    fun decryptKey(): ByteArray {
        check(!DeviceKeyVault(context).locked) { tr("Сначала подтвердите доступ к SSH-ключам отпечатком или кодом устройства.") }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply {
            init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, Base64.decode(prefs.getString(scoped("key_iv"), ""), Base64.NO_WRAP)))
        }
        return cipher.doFinal(Base64.decode(prefs.getString(scoped("key_cipher"), ""), Base64.NO_WRAP))
    }

    internal fun credentialBinding():String {
        val bytes=decryptKey()
        try { return credentialBinding(bytes) } finally { bytes.fill(0) }
    }

    internal fun credentialBinding(bytes:ByteArray):String = currentId()+":"+
        java.security.MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02x".format(it)}

    internal fun <T> withKeyFile(action: (File) -> T): T {
        require(hasKey()) { tr("Сначала импортируйте SSH-ключ") }
        val file=File.createTempFile("ssh-unlock-", ".runtime", context.cacheDir)
        try {
            val bytes=decryptKey()
            try { file.writeBytes(bytes) } finally { bytes.fill(0) }
            return action(file)
        } finally { file.delete() }
    }

    internal fun transferDocument(selectedIds: List<String>): JSONObject {
        require(selectedIds.isNotEmpty() && selectedIds.size<=32) { "Выберите от 1 до 32 серверов" }
        val selected = linkedMapOf<String,ServerProfile>()
        selectedIds.forEach { id -> resolveServerRoute(id,servers()).forEach { selected[it.id]=it } }
        val profiles = JSONArray()
        selected.values.forEach { server ->
            val scoped=SettingsStore(context,server.id)
            require(isTrustedSshPin(scoped.fingerprint)) { "Сначала подтвердите отпечаток сервера «${server.name}»" }
            require(scoped.hasKey()) { "Добавьте ключ сервера «${server.name}»" }
            val bytes=scoped.decryptKey()
            try {
                require(bytes.size<=16*1024) { "Ключ сервера «${server.name}» слишком велик для переноса" }
                profiles.put(JSONObject().put("id",server.id).put("name",server.name).put("host",server.host)
                    .put("port",server.port).put("user",server.user).put("host_key_sha256",scoped.fingerprint)
                    .put("private_key",bytes.toString(Charsets.UTF_8)).put("jump_id",server.jumpServerId ?: JSONObject.NULL))
            } finally { bytes.fill(0) }
        }
        return JSONObject().put("version",1).put("roots",JSONArray(selectedIds)).put("servers",profiles)
    }

    /** One preferences commit: existing profiles and the running session stay intact. */
    internal fun importTransferred(document: JSONObject, createProxy: Boolean = true): List<String> = synchronized(SettingsStore::class.java) {
        require(!TunnelVpnService.active) { "Сначала остановите туннель, чтобы добавить серверы" }
        val incoming=document.getJSONArray("servers")
        require(incoming.length() in 1..32) { "Некорректное число серверов" }
        val remap=(0 until incoming.length()).associate { incoming.getJSONObject(it).getString("id") to java.util.UUID.randomUUID().toString() }
        val roots=document.getJSONArray("roots").let { array -> (0 until array.length()).map { remap.getValue(array.getString(it)) } }
        val added=(0 until incoming.length()).map { index ->
            val item=incoming.getJSONObject(index)
            ServerProfile(remap.getValue(item.getString("id")),item.getString("name"),item.getString("host"),item.getInt("port"),item.getString("user"),
                if(item.isNull("jump_id"))null else remap.getValue(item.getString("jump_id")))
        }
        val all=servers()+added
        all.forEach { resolveServerRoute(it.id,all) }
        val editor=prefs.edit()
        for((index,server) in added.withIndex()) {
            val item=incoming.getJSONObject(index);val prefix="server.${server.id}."
            require(isTrustedSshPin(item.getString("host_key_sha256"))) { "Отсутствует подтверждённый отпечаток" }
            val bytes=item.getString("private_key").toByteArray(Charsets.UTF_8)
            try {
                val cipher=Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE,key()) }
                editor.putString(prefix+"key_iv",Base64.encodeToString(cipher.iv,Base64.NO_WRAP))
                    .putString(prefix+"key_cipher",Base64.encodeToString(cipher.doFinal(bytes),Base64.NO_WRAP))
            } finally { bytes.fill(0) }
            editor.putString(prefix+"name",server.name).putString(prefix+"host",server.host).putInt(prefix+"port",server.port)
                .putString(prefix+"user",server.user).putString(prefix+"jumpServerId",server.jumpServerId).putString(prefix+"fingerprint",item.getString("host_key_sha256"))
        }
        editor.putString("server_ids",JSONArray(ids()+added.map{it.id}).toString())
        if(createProxy) {
            val proxyProfiles=proxies().toMutableList();val ports=proxyProfiles.map{it.port}.toMutableSet()
            val firstNew=proxyProfiles.size
            for(id in roots) {
                val server=added.first{it.id==id};val port=(1080..65535).first{it !in ports};ports.add(port)
                proxyProfiles.add(ProxyProfile(java.util.UUID.randomUUID().toString(),server.name,id,port))
            }
            val encoded=JSONArray()
            proxyProfiles.forEach { encoded.put(JSONObject().put("id",it.id).put("name",it.name).put("serverId",it.serverId).put("port",it.port)
                .put("udpReceive",it.udpReceive?.toJson()).put("udpAgentReceive",it.udpAgentReceive?.toJson()).put("ssh",it.ssh.toJson())) }
            editor.putString("proxy_profiles",encoded.toString())
            val activeReady=activeProxy?.let{proxy->server(proxy.serverId)?.let{it.host.isNotBlank()&&it.user.isNotBlank()&&SettingsStore(context,it.id).hasKey()}}?:false
            if(!activeReady) editor.putString("active_proxy",proxyProfiles[firstNew].id)
        }
        require(!TunnelVpnService.active) { "Туннель запущен. Повторите импорт после его остановки" }
        check(editor.commit()) { "Не удалось сохранить серверы" }
        roots
    }
}
