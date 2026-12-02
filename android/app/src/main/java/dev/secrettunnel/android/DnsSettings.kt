package dev.secrettunnel.android

internal const val DEFAULT_DNS_RESOLVER = "1.1.1.1"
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
