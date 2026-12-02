// Fresh owner lookup for a final DIRECT decision. Ambiguous shared UDP binds
// are not proof that the packet belongs to an unprotected application.
DWORD st_guard_owner(BOOL ipv6, const void *local, UINT16 lp,
                     const void *remote, UINT16 rp, BOOL udp)
{
    DWORD pid = 0;
    void *table = owner_table_fetch(udp, ipv6 ? AF_INET6 : AF_INET);
    if (!table) return 0;
    static const UINT8 zero[16] = {0};
    DWORD count = *(DWORD *)table;
    for (DWORD i = 0; i < count; ++i) {
        DWORD candidate = 0;
        if (udp && !ipv6) {
            MIB_UDPROW_OWNER_PID *r = &((MIB_UDPTABLE_OWNER_PID *)table)->table[i];
            if (ntohs((UINT16)r->dwLocalPort) == lp &&
                (!r->dwLocalAddr || r->dwLocalAddr == *(const UINT32 *)local)) candidate = r->dwOwningPid;
        } else if (udp) {
            MIB_UDP6ROW_OWNER_PID *r = &((MIB_UDP6TABLE_OWNER_PID *)table)->table[i];
            if (ntohs((UINT16)r->dwLocalPort) == lp &&
                (!memcmp(r->ucLocalAddr, zero, 16) || !memcmp(r->ucLocalAddr, local, 16))) candidate = r->dwOwningPid;
        } else if (!ipv6) {
            MIB_TCPROW_OWNER_PID *r = &((MIB_TCPTABLE_OWNER_PID *)table)->table[i];
            if (ntohs((UINT16)r->dwLocalPort) == lp && ntohs((UINT16)r->dwRemotePort) == rp &&
                r->dwLocalAddr == *(const UINT32 *)local && r->dwRemoteAddr == *(const UINT32 *)remote) candidate = r->dwOwningPid;
        } else {
            MIB_TCP6ROW_OWNER_PID *r = &((MIB_TCP6TABLE_OWNER_PID *)table)->table[i];
            if (ntohs((UINT16)r->dwLocalPort) == lp && ntohs((UINT16)r->dwRemotePort) == rp &&
                !memcmp(r->ucLocalAddr, local, 16) && !memcmp(r->ucRemoteAddr, remote, 16)) candidate = r->dwOwningPid;
        }
        if (candidate) {
            if (pid && pid != candidate) return 0;
            pid = candidate;
        }
    }
    return pid;
}
