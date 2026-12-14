package dev.secrettunnel.android

internal const val DEFAULT_DNS_RESOLVER = "1.1.1.1"
internal const val ADGUARD_DNS_RESOLVER = "94.140.14.14"
internal const val ADGUARD_DNS_TLS_NAME = "dns.adguard-dns.com"
internal val DNS_PRESET_RESOLVERS = listOf(DEFAULT_DNS_RESOLVER, "9.9.9.9", "8.8.8.8", ADGUARD_DNS_RESOLVER)
internal fun isAdGuardDns(resolver:String, selected:Boolean, tlsName:String, tlsPort:Int) =
    resolver == ADGUARD_DNS_RESOLVER && selected && tlsName == ADGUARD_DNS_TLS_NAME && tlsPort == 853

internal fun dnsPresetPolicy(resolver:String, selected:Boolean, tlsEnabled:Boolean):org.json.JSONObject {
    require(resolver in DNS_PRESET_RESOLVERS)
    val tlsName = if (resolver == ADGUARD_DNS_RESOLVER || tlsEnabled) requireNotNull(dnsTlsPreset(resolver)) else ""
    return dnsPolicyJson(resolver, selected, tlsName, 853)
}
// Android disallows loopback DNS. This VPN-only address is rewritten by the SSH engine.
internal const val VPN_DNS_ADDRESS = "198.18.0.2"

/** Parsing must not call InetAddress.getByName: a bad input must never query local DNS. */
internal fun normalizeDnsResolver(value: String): String {
    val result = value.trim()
    val parts = result.split('.')
    val octets = parts.map { it.toIntOrNull() }
    require(parts.size == 4 && octets.all { it != null && it in 0..255 }
        && parts.zip(octets).all { (text, number) -> text == number.toString() }
        && octets[0]!! in 1..223) {
        "Укажите IPv4-адрес DNS-сервера, доступного с выхода SSH"
    }
    return result
}

internal fun dnsTlsPreset(resolver:String):String? = mapOf("1.1.1.1" to "one.one.one.one","9.9.9.9" to "dns.quad9.net","8.8.8.8" to "dns.google",ADGUARD_DNS_RESOLVER to ADGUARD_DNS_TLS_NAME,"94.140.15.15" to ADGUARD_DNS_TLS_NAME)[resolver]
internal fun validateDnsTls(name:String,port:Int) {
    require(port in 1..65535 && name.isNotEmpty() && name.length<=253 && name.split('.').all {
        it.length in 1..63 && Regex("[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?").matches(it)
    }) { "Укажите TLS-имя DNS-сервера и порт DoT" }
}
internal fun dnsPolicyJson(resolver:String, selected:Boolean, tlsName:String, tlsPort:Int):org.json.JSONObject {
    val value=org.json.JSONObject().put("resolver",normalizeDnsResolver(resolver)).put("domains",if(selected||tlsName.isNotBlank())"selected" else "system")
    if(tlsName.isNotBlank()) {validateDnsTls(tlsName,tlsPort);value.put("tls",org.json.JSONObject().put("server_name",tlsName).put("port",tlsPort))}
    return value
}
