// Included in the pinned relay translation unit. All state belongs to this CLI.
typedef struct ST_DNS_ENDPOINT {
    UINT8 address[16];
    UINT32 scope;
    UINT16 port;
    UINT16 family;
} ST_DNS_ENDPOINT;
typedef char st_dns_endpoint_layout[(sizeof(ST_DNS_ENDPOINT) == 24) ? 1 : -1];
extern int st_dns_register(UINT32, const ST_DNS_ENDPOINT *, const ST_DNS_ENDPOINT *, const UINT8 *, size_t);
extern size_t st_dns_reply(UINT32, const ST_DNS_ENDPOINT *, const UINT8 *, size_t, ST_DNS_ENDPOINT *, size_t);
extern void st_dns_reset(void);

static BOOL st_dns_proxy_peer(const PROXY_CONFIG *cfg, const struct sockaddr_in *peer) {
    return peer->sin_family == AF_INET && peer->sin_addr.s_addr == cfg->udp_relay_addr.sin_addr.s_addr
        && peer->sin_port == cfg->udp_relay_addr.sin_port;
}

static ST_DNS_ENDPOINT st_dns_resolver(BOOL ipv6, const void *address) {
    ST_DNS_ENDPOINT value = {0};
    value.family = ipv6 ? 6 : 4;
    value.port = 53;
    memcpy(value.address, address, ipv6 ? 16 : 4);
    return value;
}

static BOOL st_dns_track(UINT32 proxy, BOOL ipv6, UINT16 port, const void *destination,
                        const void *peer, const UINT8 *packet, size_t length) {
    ST_DNS_ENDPOINT resolver = st_dns_resolver(ipv6, destination);
    ST_DNS_ENDPOINT client = {0};
    BOOL found = FALSE;
    const UINT8 loopback6[16] = {0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1};
    // NAT made the original DNS destination the relay socket's peer. Refuse
    // unrelated hosts trying to borrow another client's tracked source port.
    BOOL local = ipv6 ? memcmp(peer, loopback6, 16) == 0 : ((const UINT8 *)peer)[0] == 127;
    if (!local && memcmp(peer, destination, ipv6 ? 16 : 4) != 0) return FALSE;
    AcquireSRWLockShared(&lock);
    for (CONNECTION_INFO *c = connection_hash_table[port % CONNECTION_HASH_SIZE]; c; c = c->next) {
        if (c->src_port != port || !c->is_udp || c->is_ipv6 != ipv6 ||
            c->orig_dest_port != 53 || c->proxy_config_id != proxy) continue;
        if (memcmp(ipv6 ? (const void *)c->orig_dest_ip6 : (const void *)&c->orig_dest_ip,
                   destination, ipv6 ? 16 : 4) != 0) continue;
        client.family = ipv6 ? 6 : 4;
        client.port = port;
        client.scope = ipv6 ? c->src_scope_id : 0;
        memcpy(client.address, ipv6 ? (const void *)c->src_ip6 : (const void *)&c->src_ip, ipv6 ? 16 : 4);
        found = TRUE;
        break;
    }
    ReleaseSRWLockShared(&lock);
    return found && st_dns_register(proxy, &resolver, &client, packet, length);
}

static BOOL st_dns_target_active(UINT32 proxy, const ST_DNS_ENDPOINT *resolver,
                                 const ST_DNS_ENDPOINT *client, size_t length) {
    BOOL found = FALSE, ipv6 = client->family == 6;
    AcquireSRWLockShared(&lock);
    for (CONNECTION_INFO *c = connection_hash_table[client->port % CONNECTION_HASH_SIZE]; c; c = c->next) {
        if (c->src_port != client->port || !c->is_udp || c->is_ipv6 != ipv6 ||
            c->orig_dest_port != 53 || c->proxy_config_id != proxy) continue;
        if (ipv6 && c->src_scope_id != client->scope) continue;
        if (memcmp(ipv6 ? (const void *)c->src_ip6 : (const void *)&c->src_ip,
                   client->address, ipv6 ? 16 : 4) != 0 ||
            memcmp(ipv6 ? (const void *)c->orig_dest_ip6 : (const void *)&c->orig_dest_ip,
                   resolver->address, ipv6 ? 16 : 4) != 0) continue;
        InterlockedExchange64((LONGLONG volatile *)&c->last_activity, (LONGLONG)GetTickCount64());
        InterlockedExchangeAdd64(&c->down_bytes, (LONG64)length);
        found = TRUE;
        break;
    }
    ReleaseSRWLockShared(&lock);
    return found;
}

static void st_dns_deliver(UINT32 proxy, BOOL ipv6, const void *source, const UINT8 *packet, size_t length) {
    ST_DNS_ENDPOINT resolver = st_dns_resolver(ipv6, source);
    ST_DNS_ENDPOINT targets[64];
    size_t count = st_dns_reply(proxy, &resolver, packet, length, targets, 64);
    for (size_t i = 0; i < count; ++i) {
        ST_DNS_ENDPOINT *client = &targets[i];
        if (!st_dns_target_active(proxy, &resolver, client, length)) continue;
        if (client->family == 4 && udp_relay_socket != INVALID_SOCKET) {
            struct sockaddr_in target = {0};
            target.sin_family = AF_INET;
            memcpy(&target.sin_addr, client->address, 4);
            target.sin_port = htons(client->port);
            sendto(udp_relay_socket, (const char *)packet, (int)length, 0, (struct sockaddr *)&target, sizeof(target));
        } else if (client->family == 6 && udp_relay_socket6 != INVALID_SOCKET) {
            struct sockaddr_in6 target = {0};
            target.sin6_family = AF_INET6;
            memcpy(&target.sin6_addr, client->address, 16);
            target.sin6_scope_id = client->scope;
            target.sin6_port = htons(client->port);
            sendto(udp_relay_socket6, (const char *)packet, (int)length, 0, (struct sockaddr *)&target, sizeof(target));
        }
    }
}
