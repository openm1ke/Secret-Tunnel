"""Add explicit system DNS routing to disposable, pinned ProxyBridge sources."""
import argparse
import json
import shutil
from pathlib import Path


def replace(source, old, new, count=1):
    actual = source.count(old)
    if actual != count:
        raise ValueError(f"Upstream DNS hook changed ({actual}, expected {count}): {old[:90]}")
    return source.replace(old, new)


def core(root):
    filter_path = Path(__file__).resolve().parents[1] / "src-tauri/src/windows_dns_filter.txt"
    (root / "st_dns_guard_filter.h").write_text(
        "#define ST_DNS_GUARD_FILTER " + json.dumps(filter_path.read_text().strip()) + "\n", encoding="utf-8")
    rules = root / "pb_rules.c"
    source = rules.read_text(encoding="utf-8-sig")
    source = replace(source, '__declspec(thread) UINT32 g_tl_rule_id = 0;', r'''
__declspec(thread) UINT32 g_tl_rule_id = 0;
static volatile LONG st_system_dns_proxy_id = 0;

// Set before Start; the CLI must refuse a missing export or invalid SOCKS config.
PROXYBRIDGE_API BOOL ProxyBridge_SetSystemDnsProxy(UINT32 id) {
    if (running) return FALSE;
    if (id) {
        PROXY_CONFIG *cfg = find_proxy_config(id);
        if (!cfg || cfg->config_id != id || cfg->type != PROXY_TYPE_SOCKS5 || !cfg->host[0] || !cfg->port)
            return FALSE;
    }
    InterlockedExchange(&st_system_dns_proxy_id, (LONG)id);
    return TRUE;
}
BOOL st_system_dns_port(UINT16 port) {
    return port == 53 && InterlockedCompareExchange(&st_system_dns_proxy_id, 0, 0) != 0;
}
static RuleAction st_system_dns_action(DWORD *pid, UINT32 *proxy) {
    UINT32 id = (UINT32)InterlockedCompareExchange(&st_system_dns_proxy_id, 0, 0);
    // The broker's original application is unknown. Do not invent a process or rule.
    if (pid) *pid = 0;
    if (proxy) *proxy = id;
    PROXY_CONFIG *cfg = find_proxy_config(id);
    return cfg && cfg->config_id == id && cfg->type == PROXY_TYPE_SOCKS5 && cfg->host[0] && cfg->port
        ? RULE_ACTION_PROXY : RULE_ACTION_BLOCK;
}
''')
    source = replace(source,
        '    g_tl_rule_localhost = FALSE; g_tl_rule_id = 0;\n    DWORD pid;',
        '    g_tl_rule_localhost = FALSE; g_tl_rule_id = 0;\n'
        '    if (st_system_dns_port(dest_port))\n'
        '        return st_system_dns_action(out_pid, out_proxy_config_id);\n'
        '    DWORD pid;', count=2)
    rules.write_text(source, encoding="utf-8")

    path = root / "ProxyBridge.c"
    source = path.read_text(encoding="utf-8-sig")
    if 'INT16 priority = 123;' not in source:
        raise ValueError("Review the parent DNS guard priority against the capture engine")
    source = replace(source, '#include "pb_internal.h"',
        '#include "pb_internal.h"\nextern BOOL st_system_dns_port(UINT16 port);')
    source = replace(source,
        'static BOOL pb_divert_send(HANDLE h, PVOID pkt, UINT len, const WINDIVERT_ADDRESS *addr)',
        '''// Final packet decision, including fast paths and untracked TCP teardown.
// A correctly redirected request already targets the local relay, not port 53.
BOOL st_system_dns_blocks_send(const void *packet, UINT length, const WINDIVERT_ADDRESS *address)
{
    if (!address->Outbound || address->Loopback || !st_system_dns_port(53)) return FALSE;
    PWINDIVERT_TCPHDR tcp = NULL;
    PWINDIVERT_UDPHDR udp = NULL;
    WinDivertHelperParsePacket(packet, length, NULL, NULL, NULL, NULL, NULL, &tcp, &udp, NULL, NULL, NULL, NULL);
    return (tcp && ntohs(tcp->DstPort) == 53) || (udp && ntohs(udp->DstPort) == 53);
}
static BOOL pb_divert_send(HANDLE h, PVOID pkt, UINT len, const WINDIVERT_ADDRESS *addr)''')
    source = replace(source, '    if (WinDivertSend(h, pkt, len, NULL, addr))',
        '''    // Intentional drop is a completed decision, not a reinjection error.
    if (st_system_dns_blocks_send(pkt, len, addr)) return TRUE;
    if (WinDivertSend(h, pkt, len, NULL, addr))''')
    source = replace(source,
        '            NULL, NULL, &tcp_header, &udp_header, NULL, NULL, NULL, NULL);',
        '''            NULL, NULL, &tcp_header, &udp_header, NULL, NULL, NULL, NULL);
        // Keep local resolvers local. Their external upstream is captured separately.
        if (addr.Outbound && addr.Loopback &&
            ((udp_header && st_system_dns_port(ntohs(udp_header->DstPort))) ||
             (tcp_header && st_system_dns_port(ntohs(tcp_header->DstPort))))) {
            WinDivertSend(windivert_handle, packet, packet_len, NULL, &addr);
            continue;
        }''')
    source = replace(source,
        'if (udp_direct_cached(TRUE, ipv6_header->DstAddr, sp, dp))',
        'if (!st_system_dns_port(dp) && udp_direct_cached(TRUE, ipv6_header->DstAddr, sp, dp))')
    source = replace(source,
        'if (udp_direct_cached(FALSE, &dest_ip, src_port, dest_port))',
        'if (!st_system_dns_port(dest_port) && udp_direct_cached(FALSE, &dest_ip, src_port, dest_port))')
    source = replace(source, 'BOOL was_direct = port_is_direct(sp);',
        'BOOL was_direct = !st_system_dns_port(ntohs(tcp_header->DstPort)) && port_is_direct(sp);', count=2)
    # IPv6 DNS commonly targets a link-local router. It must not bypass the mode.
    source = replace(source,
        'if (is_ipv6_multicast_or_linklocal((const UINT8*)ipv6_header->DstAddr))',
        'if (!st_system_dns_port(dp) && is_ipv6_multicast_or_linklocal((const UINT8*)ipv6_header->DstAddr))', count=2)
    source = replace(source,
        'if (action == RULE_ACTION_PROXY && is_broadcast_or_multicast(dest_ip))',
        'if (action == RULE_ACTION_PROXY && !st_system_dns_port(dest_port) && is_broadcast_or_multicast(dest_ip))')
    source = replace(source,
        'if (action == RULE_ACTION_PROXY && is_broadcast_or_multicast(orig_dest_ip))',
        'if (action == RULE_ACTION_PROXY && !st_system_dns_port(orig_dest_port) && is_broadcast_or_multicast(orig_dest_ip))')
    # A router advertised as fe80:: needs the original interface on replies.
    # NAT addresses alone cannot identify its link on a multi-interface host.
    for call in (
        'add_connection_v6(sp, TRUE, (const UINT8*)ipv6_header->SrcAddr, (const UINT8*)ipv6_header->DstAddr, dp, pcid6u, pid6u, g_tl_rule_id)',
        'add_connection_v6(sp, FALSE, (const UINT8*)ipv6_header->SrcAddr, (const UINT8*)ipv6_header->DstAddr, dp, proxy_config_id6, pid6, g_tl_rule_id)',
    ):
        source = replace(source, call, call[:-1] + ', addr.Network.IfIdx)')
    path.write_text(source, encoding="utf-8")

    old_add = 'void add_connection_v6(UINT16 src_port, BOOL is_udp, const UINT8 src_ip6[16], const UINT8 dest_ip6[16], UINT16 dest_port, UINT32 proxy_config_id, DWORD pid, UINT32 rule_id)'
    new_add = old_add[:-1] + ', UINT32 scope_id)'
    old_find = 'BOOL find_v6_udp_sender(const UINT8 orig_dest_ip6[16], UINT16 orig_dest_port, UINT8 src_ip6[16], UINT16 *src_port, UINT32 acct_down)'
    new_find = old_find.replace('UINT32 acct_down)', 'UINT32 *scope_id, UINT32 acct_down)')
    path = root / 'pb_internal.h'
    source = path.read_text(encoding='utf-8-sig')
    source = replace(source, old_add, new_add)
    source = replace(source, old_find, new_find)
    source = replace(source, '    UINT8  src_ip6[16];', '    UINT32 src_scope_id;\n    UINT8  src_ip6[16];')
    path.write_text(source, encoding='utf-8')

    path = root / 'pb_conntrack.c'
    source = path.read_text(encoding='utf-8-sig')
    source = replace(source, old_add, new_add)
    source = replace(source, old_find, new_find)
    source = replace(source, '            memcpy(existing->src_ip6, src_ip6, 16);',
        '            existing->src_scope_id = (src_ip6[0] == 0xfe && (src_ip6[1] & 0xc0) == 0x80) ? scope_id : 0;\n'
        '            memcpy(existing->src_ip6, src_ip6, 16);')
    source = replace(source, '    memcpy(conn->src_ip6, src_ip6, 16);',
        '    conn->src_scope_id = (src_ip6[0] == 0xfe && (src_ip6[1] & 0xc0) == 0x80) ? scope_id : 0;\n'
        '    memcpy(conn->src_ip6, src_ip6, 16);')
    source = replace(source, '                *src_port = conn->src_port;',
        '                *src_port = conn->src_port;\n'
        '                if (scope_id) *scope_id = conn->src_scope_id;')
    path.write_text(source, encoding='utf-8')

    path = root / 'pb_relay.c'
    source = path.read_text(encoding='utf-8-sig')
    source = replace(source, '                    UINT8 target_ip6[16];\n                    UINT16 target_port = 0;',
        '                    UINT8 target_ip6[16];\n                    UINT16 target_port = 0;\n                    UINT32 target_scope = 0;')
    source = replace(source, 'find_v6_udp_sender(src_ip6, src_port, target_ip6, &target_port,',
        'find_v6_udp_sender(src_ip6, src_port, target_ip6, &target_port, &target_scope,')
    source = replace(source, '                        t6.sin6_port = htons(target_port);',
        '                        t6.sin6_port = htons(target_port);\n'
        '                        t6.sin6_scope_id = target_scope;')
    shutil.copyfile(Path(__file__).parent / 'native/windows_dns_relay.h', root / 'st_dns_relay.h')
    source = replace(source, '#include "pb_internal.h"', '#include "pb_internal.h"\n#include "st_dns_relay.h"')
    source = replace(source, '    int recv_len, from_len = 0;',
        '    int recv_len, from_len = 0;\n    st_dns_reset();')
    source = replace(source, '                    send_buf[0] = 0;\n                    send_buf[1] = 0;',
        '''                    if (dest_port == 53 && !st_dns_track(proxy_config_id, FALSE, from_port,
                        &dest_ip, &from_addr.sin_addr, recv_buf, (size_t)recv_len)) goto st_dns_v4_done;
                    send_buf[0] = 0;
                    send_buf[1] = 0;''')
    source = replace(source, '        if (assoc_replaced) continue;   // rebuild read_fds before inspecting new sockets',
        'st_dns_v4_done:\n        if (assoc_replaced) continue;   // rebuild read_fds before inspecting new sockets')
    source = replace(source, '                    UINT16 src_port = (recv_buf[8]<<8)|recv_buf[9];',
        '''                    UINT16 src_port = (recv_buf[8]<<8)|recv_buf[9];
                    if (src_port == 53) {
                        if (recv_buf[0] || recv_buf[1] || !st_dns_proxy_peer(cfg, &from_addr)) continue;
                        st_dns_deliver(cfg->config_id, FALSE, &src_ip, &recv_buf[10], (size_t)(recv_len-10));
                        continue;
                    }''')
    source = replace(source, '                    UINT16 src_port = (recv_buf[20]<<8)|recv_buf[21];',
        '''                    UINT16 src_port = (recv_buf[20]<<8)|recv_buf[21];
                    if (src_port == 53) {
                        if (recv_buf[0] || recv_buf[1] || !st_dns_proxy_peer(cfg, &from_addr)) continue;
                        st_dns_deliver(cfg->config_id, TRUE, src_ip6, &recv_buf[22], (size_t)(recv_len-22));
                        continue;
                    }''')
    source = replace(source, '                            send_buf[0] = 0; send_buf[1] = 0; send_buf[2] = 0;',
        '''                            if (dest_port == 53 && !st_dns_track(proxy_config_id, TRUE, from_port,
                                dest_ip6, &from_addr6.sin6_addr, recv_buf, (size_t)recv_len)) continue;
                            send_buf[0] = 0; send_buf[1] = 0; send_buf[2] = 0;''')
    source = replace(source, '    // Clean up all proxy UDP sockets', '    st_dns_reset();\n    // Clean up all proxy UDP sockets')
    path.write_text(source, encoding='utf-8')


def cli(path):
    source = path.read_text(encoding="utf-8-sig")
    source = replace(source, '    int         traffic_logging;',
        '    int         traffic_logging;\n    int         system_dns;')
    source = replace(source,
        '    prof->traffic_logging     = jbool(json, "IsTrafficLoggingEnabled",  true)  ? 1 : 0;',
        '    prof->traffic_logging     = jbool(json, "IsTrafficLoggingEnabled",  true)  ? 1 : 0;\n'
        '    prof->system_dns = jbool(json, "SecretTunnelSystemDns", false) ? 1 : 0;')
    source = replace(source, '    int ok = 0, fail = 0;', r'''
    if (prof.system_dns) {
        typedef BOOL (*SetSystemDns)(uint32_t);
        SetSystemDns configure = (SetSystemDns)GetProcAddress(g_hDll, "ProxyBridge_SetSystemDnsProxy");
        uint32_t main_proxy = 0;
        for (int j = 0; j < id_map_n; ++j)
            if (id_map[j].profile_id == 1) main_proxy = id_map[j].dll_id;
        if (!configure || !main_proxy || !configure(main_proxy)) {
            fprintf(stderr, "ERROR: System DNS protection is unsupported or invalid.\n");
            FreeLibrary(g_hDll);
            return 1;
        }
        printf("System DNS TCP/UDP port 53: main SOCKS, independent of process ownership.\n");
    }
    int ok = 0, fail = 0;''')
    path.write_text(source, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--cli", action="store_true")
    args = parser.parse_args()
    cli(args.path) if args.cli else core(args.path)
