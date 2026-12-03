// Uses actual native matching/DNS cache without starting WinDivert.
#include "pb_internal.h"
#include <assert.h>
#include "st_dns_guard_filter.h"
#include "st_dns_relay.h"
extern int st_regex_match(const char *, const char *);
extern BOOL st_find_webview_owner(DWORD pid, const char *image, char *owner, DWORD capacity);
extern __declspec(thread) char st_webview_owner[MAX_PROCESS_NAME];
extern BOOL ProxyBridge_SetSystemDnsProxy(UINT32 id);
extern BOOL st_system_dns_port(UINT16 port);
extern BOOL ProxyBridge_SetStrictGuard(BOOL);
extern BOOL st_system_dns_blocks_send(const void *, UINT, const WINDIVERT_ADDRESS *);
static void check_dns_send_guard(BOOL enabled) {
    for (int ipv6 = 0; ipv6 <= 1; ++ipv6) for (int tcp = 0; tcp <= 1; ++tcp) {
        UINT8 packet[80] = {0};
        UINT offset = ipv6 ? 40 : 20, size = offset + (tcp ? 20 : 8);
        if (ipv6) {
            WINDIVERT_IPV6HDR *ip = (WINDIVERT_IPV6HDR *)packet;
            ip->Version = 6; ip->Length = htons((UINT16)(size - offset));
            ip->NextHdr = tcp ? IPPROTO_TCP : IPPROTO_UDP; ip->HopLimit = 64;
        } else {
            WINDIVERT_IPHDR *ip = (WINDIVERT_IPHDR *)packet;
            ip->Version = 4; ip->HdrLength = 5; ip->Length = htons((UINT16)size);
            ip->Protocol = tcp ? IPPROTO_TCP : IPPROTO_UDP; ip->TTL = 64;
        }
        UINT16 *ports = (UINT16 *)(packet + offset);
        ports[0] = htons(23456); ports[1] = htons(53);
        if (tcp) {
            WINDIVERT_TCPHDR *header = (WINDIVERT_TCPHDR *)(packet + offset);
            header->HdrLength = 5; header->Rst = 1;
        } else ((WINDIVERT_UDPHDR *)(packet + offset))->Length = htons(8);
        WINDIVERT_ADDRESS address = {0};
        address.Layer = WINDIVERT_LAYER_NETWORK; address.IPv6 = ipv6; address.Outbound = 1;
        assert(st_system_dns_blocks_send(packet, size, &address) == enabled);
        address.Impostor = 1;
        assert(st_system_dns_blocks_send(packet, size, &address) == enabled);
        address.Loopback = 1;
        assert(!st_system_dns_blocks_send(packet, size, &address));
        address.Loopback = 0; address.Outbound = 0;
        assert(!st_system_dns_blocks_send(packet, size, &address));
        address.Outbound = 1; ports[1] = htons(34010);  // Redirected request.
        assert(!st_system_dns_blocks_send(packet, size, &address));
    }
}
static void check_dns_guard_filter(void) {
    // Evaluate the production filter with the real WinDivert parser, without
    // loading a driver. Both stacks/protocols must match only outbound DNS.
    for (int ipv6 = 0; ipv6 <= 1; ++ipv6) for (int tcp = 0; tcp <= 1; ++tcp) {
        UINT8 packet[80] = {0};
        UINT offset = ipv6 ? 40 : 20;
        UINT size = offset + (tcp ? 20 : 8);
        if (ipv6) {
            WINDIVERT_IPV6HDR *ip = (WINDIVERT_IPV6HDR *)packet;
            ip->Version = 6; ip->Length = htons((UINT16)(size - offset));
            ip->NextHdr = tcp ? IPPROTO_TCP : IPPROTO_UDP; ip->HopLimit = 64;
        } else {
            WINDIVERT_IPHDR *ip = (WINDIVERT_IPHDR *)packet;
            ip->Version = 4; ip->HdrLength = 5; ip->Length = htons((UINT16)size);
            ip->Protocol = tcp ? IPPROTO_TCP : IPPROTO_UDP; ip->TTL = 64;
        }
        UINT16 *ports = (UINT16 *)(packet + offset);
        ports[0] = htons(23456); ports[1] = htons(53);
        if (tcp) ((WINDIVERT_TCPHDR *)(packet + offset))->HdrLength = 5;
        else ((WINDIVERT_UDPHDR *)(packet + offset))->Length = htons(8);
        WINDIVERT_ADDRESS address = {0};
        address.Layer = WINDIVERT_LAYER_NETWORK; address.IPv6 = ipv6; address.Outbound = 1;
        assert(WinDivertHelperEvalFilter(ST_DNS_GUARD_FILTER, packet, size, &address));
        address.Impostor = 1;
        assert(WinDivertHelperEvalFilter(ST_DNS_GUARD_FILTER, packet, size, &address));
        address.Loopback = 1;
        assert(!WinDivertHelperEvalFilter(ST_DNS_GUARD_FILTER, packet, size, &address));
        address.Loopback = 0; address.Outbound = 0;
        assert(!WinDivertHelperEvalFilter(ST_DNS_GUARD_FILTER, packet, size, &address));
        address.Outbound = 1; ports[1] = htons(443);
        assert(!WinDivertHelperEvalFilter(ST_DNS_GUARD_FILTER, packet, size, &address));
    }
}
static void encode(const char *pattern, char *out) {
    strcpy(out,"stregex:"); out+=8;
    while(*pattern) {sprintf(out,"%02x",(unsigned char)*pattern++);out+=2;}
}
static void check_dns_relay_ffi(UINT32 proxy) {
    UINT32 source = inet_addr("192.0.2.7"), resolver = inet_addr("203.0.113.53"), stranger = inet_addr("192.0.2.8");
    UINT8 packet[] = {0x61,0x59,1,0,0,1,0,0,0,0,0,0,1,'a',0,0,1,0,1};
    st_dns_reset();
    add_connection(23452,TRUE,source,resolver,53,proxy,0,0);
    add_connection(23453,TRUE,source,resolver,53,proxy,0,0);
    assert(!st_dns_track(proxy,FALSE,23452,&resolver,&stranger,packet,sizeof(packet)));
    assert(st_dns_track(proxy,FALSE,23452,&resolver,&resolver,packet,sizeof(packet)));
    assert(st_dns_track(proxy,FALSE,23453,&resolver,&resolver,packet,sizeof(packet)));
    ST_DNS_ENDPOINT dns = st_dns_resolver(FALSE,&resolver), clients[64];
    packet[2] |= 0x80;
    assert(st_dns_reply(proxy+100,&dns,packet,sizeof(packet),clients,64) == 0);
    assert(st_dns_reply(proxy,&dns,packet,sizeof(packet),clients,64) == 2);
    assert(clients[0].family == 4 && clients[0].port == 23452 && memcmp(clients[0].address,&source,4) == 0);
    assert(clients[1].port == 23453);
    assert(st_dns_target_active(proxy,&dns,&clients[0],sizeof(packet)));
    remove_connection(23452,TRUE,FALSE);
    assert(!st_dns_target_active(proxy,&dns,&clients[0],sizeof(packet)));
    remove_connection(23453,TRUE,FALSE);
    st_dns_reset();
}
static void check_ipv6_reply_scope(UINT32 proxy) {
    const UINT8 client[16] = {0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2};
    const UINT8 router[16] = {0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    UINT8 result[16] = {0};
    UINT16 port = 0;
    UINT32 scope = 0;
    add_connection_v6(23451, TRUE, client, router, 53, proxy, 0, 0, 17);
    assert(find_v6_udp_sender(router, 53, result, &port, &scope, 0));
    assert(port == 23451 && scope == 17 && memcmp(result, client, 16) == 0);
    add_connection_v6(23451, TRUE, client, router, 53, proxy, 0, 0, 23);
    assert(find_v6_udp_sender(router, 53, result, &port, &scope, 0) && scope == 23);
    remove_connection(23451, TRUE, TRUE);
    const UINT8 global[16] = {0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2};
    add_connection_v6(23451, TRUE, global, router, 53, proxy, 0, 0, 17);
    assert(find_v6_udp_sender(router, 53, result, &port, &scope, 0) && scope == 0);
    remove_connection(23451, TRUE, TRUE);
}
static void check_webview_owner(void) {
    char exe[MAX_PATH], directory[MAX_PATH], child[MAX_PATH], command[MAX_PATH + 32];
    assert(GetModuleFileNameA(NULL, exe, sizeof(exe)) > 0);
    assert(GetTempPathA(sizeof(directory), directory) > 0);
    char scratch[MAX_PATH];
    assert(GetTempFileNameA(directory, "stw", 0, scratch));
    assert(DeleteFileA(scratch));
    assert(CreateDirectoryA(scratch, NULL));
    assert(sprintf_s(child, sizeof(child), "%s\\msedgewebview2.exe", scratch) > 0);
    assert(CopyFileA(exe, child, TRUE));
    assert(sprintf_s(command, sizeof(command), "\"%s\" --webview-child", child) > 0);
    STARTUPINFOA startup = {0};
    PROCESS_INFORMATION process = {0};
    startup.cb = sizeof(startup);
    assert(CreateProcessA(child, command, NULL, NULL, FALSE, CREATE_SUSPENDED,
        NULL, NULL, &startup, &process));
    char owner[MAX_PROCESS_NAME] = {0};
    BOOL found = st_find_webview_owner(process.dwProcessId, child, owner, sizeof(owner));
    TerminateProcess(process.hProcess, 0);
    WaitForSingleObject(process.hProcess, 3000);
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    assert(DeleteFileA(child));
    assert(RemoveDirectoryA(scratch));
    assert(found && _stricmp(owner, exe) == 0);
}

#include "st_proxy_loopback.h"
static void check_proxy_loopback(void) {
    WINDIVERT_ADDRESS address = {0}; address.Outbound = 1; address.Loopback = 1;
    WINDIVERT_IPHDR ip = {0}; WINDIVERT_TCPHDR tcp = {0};
    ip.SrcAddr = ip.DstAddr = inet_addr("127.0.0.1");
    tcp.SrcPort = htons(1080); tcp.DstPort = htons(51000); tcp.Syn = tcp.Ack = 1;
    assert(ProxyBridge_SetStrictGuard(TRUE));
    cache_pid(ip.SrcAddr,1080,0xfffffffe,FALSE);
    assert(check_process_rule(ip.SrcAddr,1080,ip.DstAddr,51000,FALSE,NULL,NULL)==RULE_ACTION_BLOCK);
    assert(st_proxy_loopback_tcp(&address,&ip,&tcp)); // listener's SYN/ACK
    remove_cached_pid(ip.SrcAddr,1080,FALSE);
    tcp.SrcPort = htons(51000); tcp.DstPort = htons(1080); tcp.Ack = 0;
    assert(st_proxy_loopback_tcp(&address,&ip,&tcp)); // client's SYN
    assert(!st_proxy_loopback_tcp(&address,&ip,NULL));
    address.Loopback = 0; assert(!st_proxy_loopback_tcp(&address,&ip,&tcp));
    address.Loopback = 1; ip.SrcAddr = inet_addr("192.0.2.1");
    assert(!st_proxy_loopback_tcp(&address,&ip,&tcp));
    ip.SrcAddr = inet_addr("127.0.0.1"); ip.DstAddr = inet_addr("203.0.113.53");
    tcp.SrcPort = htons(1080); tcp.DstPort = htons(443);
    assert(!st_proxy_loopback_tcp(&address,&ip,&tcp)); // port alone is not a bypass
    ip.DstAddr = inet_addr("127.0.0.1");
    tcp.SrcPort = htons(51000); tcp.DstPort = htons(1081);
    assert(!st_proxy_loopback_tcp(&address,&ip,&tcp)); // unconfigured local port
    assert(ProxyBridge_SetStrictGuard(FALSE));
}

int main(void) {
    check_dns_guard_filter();
    dns_cache_init();
    UINT32 cfg=ProxyBridge_AddProxyConfig(PROXY_TYPE_SOCKS5,"127.0.0.1",1080,"","",TRUE);
    check_proxy_loopback();
    assert(cfg);
    check_dns_relay_ffi(cfg);
    check_ipv6_reply_scope(cfg);
    char specific[2200]={0}, all[2200]={0}, comma[2200]={0};
    encode("(?:.*\\.)?example\\.com",specific);
    encode(".*",all); encode("[a-z]{1,4}\\.example\\.com",comma);
    assert(st_regex_match(comma,"cdn.example.com"));
    assert(!st_regex_match(specific,"example.com.evil"));
    assert(ProxyBridge_AddRule("client.exe","*","*","*",RULE_PROTOCOL_BOTH,RULE_ACTION_DIRECT,0,FALSE)==1);
    assert(ProxyBridge_AddRule("*","*","*",specific,RULE_PROTOCOL_BOTH,RULE_ACTION_DIRECT,0,FALSE)==2);
    assert(ProxyBridge_AddRule("*","*","*",all,RULE_PROTOCOL_BOTH,RULE_ACTION_PROXY,cfg,FALSE)==3);
    assert(ProxyBridge_DisableRule(3));
    assert(ProxyBridge_AddRule("firefox.exe","*","*","*",RULE_PROTOCOL_BOTH,RULE_ACTION_PROXY,cfg,FALSE)==4);
    assert(ProxyBridge_AddRule("*","*","*","*",RULE_PROTOCOL_BOTH,RULE_ACTION_DIRECT,0,FALSE)==5);
    UINT32 known=inet_addr("192.0.2.1"), unknown=inet_addr("192.0.2.2"), winner=0;
    dns_cache_store(known,"CDN.EXAMPLE.COM");
    assert(match_rule("firefox.exe",known,443,FALSE,&winner)==RULE_ACTION_DIRECT && g_tl_rule_id==2);
    assert(match_rule("firefox.exe",known,443,TRUE,&winner)==RULE_ACTION_DIRECT && g_tl_rule_id==2);
    assert(match_rule("firefox.exe",unknown,443,FALSE,&winner)==RULE_ACTION_PROXY && g_tl_rule_id==4);
    assert(match_rule("other.exe",unknown,443,FALSE,&winner)==RULE_ACTION_DIRECT && g_tl_rule_id==5);
    assert(match_rule("client.exe",known,443,FALSE,&winner)==RULE_ACTION_DIRECT && g_tl_rule_id==1);
    const UINT8 ip6[16]={0x20,1,0x0d,0xb8,0,0,0,0,0,0,0,0,0,0,0,1};
    dns_cache_store_v6(ip6,"example.com");
    assert(match_rule_v6("firefox.exe",ip6,443,TRUE,&winner)==RULE_ACTION_DIRECT && g_tl_rule_id==2);
    assert(ProxyBridge_DisableRule(2));
    assert(g_has_domain_rules); // disabled domain rules can still be observed
    assert(match_rule("firefox.exe",known,443,FALSE,&winner)==RULE_ACTION_PROXY && g_tl_rule_id==4);
    assert(ProxyBridge_EnableRule(3));
    assert(match_rule("other.exe",known,443,TRUE,&winner)==RULE_ACTION_PROXY && g_tl_rule_id==3);
    assert(!ProxyBridge_AddRule("*","*","*","stregex:5b",RULE_PROTOCOL_BOTH,RULE_ACTION_DIRECT,0,FALSE));
    assert(ProxyBridge_DisableRule(3));
    UINT32 secondary = ProxyBridge_AddProxyConfig(PROXY_TYPE_SOCKS5,"127.0.0.1",1081,"","",TRUE);
    assert(secondary && secondary != cfg);
    assert(ProxyBridge_AddRule("dorion.exe","*","*","*",RULE_PROTOCOL_UDP,RULE_ACTION_PROXY,secondary,FALSE));
    assert(ProxyBridge_AddRule("dorion.exe","*","*","*",RULE_PROTOCOL_BOTH,RULE_ACTION_PROXY,cfg,FALSE));
    strcpy_s(st_webview_owner, MAX_PROCESS_NAME, "C:\\Apps\\Dorion.exe");
    assert(match_rule("msedgewebview2.exe",unknown,443,TRUE,&winner)==RULE_ACTION_PROXY && winner==secondary);
    assert(match_rule("msedgewebview2.exe",unknown,443,FALSE,&winner)==RULE_ACTION_PROXY && winner==cfg);
    strcpy_s(st_webview_owner, MAX_PROCESS_NAME, "C:\\Apps\\Other.exe");
    assert(match_rule("msedgewebview2.exe",unknown,443,TRUE,&winner)==RULE_ACTION_DIRECT);
    st_webview_owner[0] = 0;
    // A broker/no-owner packet must not escape via the ordinary PID=0 bypass.
    // DNS always uses the main proxy, even with DIRECT and voice rules present.
    assert(!ProxyBridge_SetSystemDnsProxy(0x7fffffff));
    assert(ProxyBridge_EnableRule(2));
    assert(ProxyBridge_SetSystemDnsProxy(cfg));
    check_dns_send_guard(TRUE);
    assert(st_system_dns_port(53) && !st_system_dns_port(443) && !st_system_dns_port(853));
    for (int udp = 0; udp <= 1; ++udp) {
        DWORD owner = 99999;
        winner = 0;
        assert(check_process_rule(0, 0, known, 53, udp, &owner, &winner) == RULE_ACTION_PROXY);
        assert(winner == cfg && owner == 0);
        UINT8 linklocal[16] = {0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
        winner = 0; owner = 99999;
        assert(check_process_rule_v6(ip6, 0, linklocal, 53, udp, &owner, &winner) == RULE_ACTION_PROXY);
        assert(winner == cfg && owner == 0);
    }
    assert(ProxyBridge_SetSystemDnsProxy(0));
    check_dns_send_guard(FALSE);
    assert(!st_system_dns_port(53));
    assert(ProxyBridge_SetStrictGuard(TRUE));
    assert(check_process_rule(0,0,known,443,TRUE,NULL,NULL)==RULE_ACTION_BLOCK);
    assert(check_process_rule_v6(ip6,0,ip6,443,TRUE,NULL,NULL)==RULE_ACTION_BLOCK);
    assert(ProxyBridge_SetStrictGuard(FALSE));
    check_webview_owner();
    puts("PASS: native IPv4/IPv6 TCP/UDP routing, independent system DNS, unknown-owner DNS, priority isolation, reset and process rules.");
    return 0;
}
