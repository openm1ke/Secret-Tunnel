// Both halves of a connection to our configured local SOCKS belong to the
// transport. In particular, a listener's SYN/ACK must not use a source-port
// PID cache left by a previous GUI process on that same listening port.
static BOOL st_proxy_loopback_tcp(const WINDIVERT_ADDRESS *address,
                                 const WINDIVERT_IPHDR *ip,
                                 const WINDIVERT_TCPHDR *tcp)
{
    if (!st_guard_enabled || !address->Loopback || !ip || !tcp ||
        (ntohl(ip->SrcAddr) >> 24) != 127 || (ntohl(ip->DstAddr) >> 24) != 127)
        return FALSE;
    int count = g_proxy_config_count;
    if (count > MAX_PROXY_CONFIGS) count = MAX_PROXY_CONFIGS;
    for (int i = 0; i < count; ++i) {
        const PROXY_CONFIG *config = &g_proxy_configs[i];
        if (config->config_id && config->port &&
            ((config->resolved_ip == ip->SrcAddr && config->port == ntohs(tcp->SrcPort)) ||
             (config->resolved_ip == ip->DstAddr && config->port == ntohs(tcp->DstPort))))
            return TRUE;
    }
    return FALSE;
}
