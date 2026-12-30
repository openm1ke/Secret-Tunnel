// Uses actual native matching/DNS cache without starting WinDivert.
#include "pb_internal.h"
#include <assert.h>
#include "st_dns_guard_filter.h"
#include "st_dns_relay.h"
#include "st_tcp_batch.h"
extern int st_regex_match(const char *, const char *);
extern BOOL st_find_webview_owner(DWORD pid, const char *image, char *owner, DWORD capacity);
extern __declspec(thread) char st_webview_owner[MAX_PROCESS_NAME];
extern BOOL ProxyBridge_SetSystemDnsProxy(UINT32 id);
extern BOOL st_system_dns_port(UINT16 port);
extern BOOL ProxyBridge_SetStrictGuard(BOOL);
extern void ProxyBridge_SetFollowChildren(BOOL);
extern void ProxyBridge_SetAllApps(BOOL);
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
static int family_child(const char *ready) {
    WSADATA wsa;
    assert(WSAStartup(MAKEWORD(2, 2), &wsa) == 0);
    SOCKET sockets[4];
    UINT16 ports[4];
    for (int i = 0; i < 4; ++i) {
        int family = i < 2 ? AF_INET : AF_INET6;
        int type = (i % 2) ? SOCK_DGRAM : SOCK_STREAM;
        SOCKADDR_STORAGE address = {0};
        address.ss_family = family;
        int length = sizeof(SOCKADDR_IN);
        if (family == AF_INET) {
            ((SOCKADDR_IN *)&address)->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        } else {
            ((SOCKADDR_IN6 *)&address)->sin6_addr.u.Byte[15] = 1;
            length = sizeof(SOCKADDR_IN6);
        }
        sockets[i] = socket(family, type, 0);
        assert(sockets[i] != INVALID_SOCKET);
        assert(bind(sockets[i], (SOCKADDR *)&address, length) == 0);
        if (type == SOCK_STREAM) assert(listen(sockets[i], 1) == 0);
        assert(getsockname(sockets[i], (SOCKADDR *)&address, &length) == 0);
        ports[i] = ntohs(family == AF_INET ? ((SOCKADDR_IN *)&address)->sin_port
            : ((SOCKADDR_IN6 *)&address)->sin6_port);
    }
    FILE *signal = NULL;
    assert(fopen_s(&signal, ready, "w") == 0);
    fprintf(signal, "%hu %hu %hu %hu\n", ports[0], ports[1], ports[2], ports[3]);
    fclose(signal);
    Sleep(10000);
    for (int i = 0; i < 4; ++i) closesocket(sockets[i]);
    WSACleanup();
    return 0;
}

static void check_process_family(UINT32 main_proxy, UINT32 udp_proxy) {
    char exe[MAX_PATH], executable_directory[MAX_PATH], directory[MAX_PATH];
    char child[MAX_PATH], ready[MAX_PATH], command[2 * MAX_PATH + 32];
    assert(GetModuleFileNameA(NULL, exe, sizeof(exe)) > 0);
    assert(strcpy_s(executable_directory, sizeof(executable_directory), exe) == 0);
    char *filename = strrchr(executable_directory, '\\');
    assert(filename);
    *filename = '\0';
    assert(GetTempPathA(sizeof(directory), directory) > 0);
    char scratch[MAX_PATH];
    assert(GetTempFileNameA(directory, "stw", 0, scratch));
    assert(DeleteFileA(scratch));
    assert(CreateDirectoryA(scratch, NULL));
    assert(sprintf_s(child, sizeof(child), "%s\\msedgewebview2.exe", scratch) > 0);
    assert(sprintf_s(ready, sizeof(ready), "%s\\ports.txt", scratch) > 0);
    assert(CopyFileA(exe, child, TRUE));
    assert(sprintf_s(command, sizeof(command), "\"%s\" --family-child \"%s\"", child, ready) > 0);
    STARTUPINFOA startup = {0};
    PROCESS_INFORMATION process = {0};
    startup.cb = sizeof(startup);
    assert(ProxyBridge_AddRule(exe, "*", "*", "*", RULE_PROTOCOL_UDP, RULE_ACTION_PROXY, udp_proxy, FALSE));
    assert(ProxyBridge_AddRule(exe, "*", "*", "*", RULE_PROTOCOL_BOTH, RULE_ACTION_PROXY, main_proxy, FALSE));
    ProxyBridge_SetFollowChildren(TRUE);
    // The rules are active before the helper exists.
    assert(CreateProcessA(child, command, NULL, NULL, FALSE, CREATE_NO_WINDOW,
        NULL, executable_directory, &startup, &process));
    char owner[MAX_PROCESS_NAME] = {0};
    BOOL found = st_find_webview_owner(process.dwProcessId, child, owner, sizeof(owner));
    assert(found && _stricmp(owner, exe) == 0);
    UINT32 destination = inet_addr("192.0.2.9"), selected = 0;
    UINT8 destination6[16] = {0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9};
    UINT16 ports[4];
    ULONGLONG socket_deadline = GetTickCount64() + 5000;
    for (;;) {
        FILE *signal = NULL;
        if (fopen_s(&signal, ready, "r") == 0) {
            int count = fscanf_s(signal, "%hu %hu %hu %hu", &ports[0], &ports[1], &ports[2], &ports[3]);
            fclose(signal);
            if (count == 4) break;
        }
        assert(GetTickCount64() < socket_deadline);
        Sleep(25);
    }
    // Exercise owner lookup from real sockets created by the late child.
    const UINT8 loopback6[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    for (int udp = 0; udp <= 1; ++udp) {
        DWORD pid = 0;
        UINT32 expected = udp ? udp_proxy : main_proxy;
        assert(check_process_rule(htonl(INADDR_LOOPBACK), ports[udp], destination, 443, udp, &pid, &selected) == RULE_ACTION_PROXY);
        assert(pid == process.dwProcessId && selected == expected);
        assert(check_process_rule_v6(loopback6, ports[2 + udp], destination6, 443, udp, &pid, &selected) == RULE_ACTION_PROXY);
        assert(pid == process.dwProcessId && selected == expected);
    }
    st_match_family_begin(process.dwProcessId);
    for (int udp = 0; udp <= 1; ++udp) {
        UINT32 expected = udp ? udp_proxy : main_proxy;
        assert(match_rule(child, destination, 443, udp, &selected) == RULE_ACTION_PROXY && selected == expected);
        assert(match_rule_v6(child, destination6, 443, udp, &selected) == RULE_ACTION_PROXY && selected == expected);
        // A direct exception for the actual executable must still win.
        assert(match_rule("client.exe", destination, 443, udp, &selected) == RULE_ACTION_DIRECT);
    }
    st_match_family_begin(0);
    assert(match_rule(child, destination, 443, FALSE, &selected) == RULE_ACTION_DIRECT);
    ProxyBridge_SetFollowChildren(FALSE);
    st_match_family_begin(process.dwProcessId);
    assert(match_rule(child, destination, 443, FALSE, &selected) == RULE_ACTION_DIRECT);
    st_match_family_begin(0);
    assert(TerminateProcess(process.hProcess, 0));
    assert(WaitForSingleObject(process.hProcess, 3000) == WAIT_OBJECT_0);
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    assert(DeleteFileA(ready));
    assert(SetFileAttributesA(child, FILE_ATTRIBUTE_NORMAL));
    // The executable may still be open in a scanner after its process exits.
    ULONGLONG deadline = GetTickCount64() + 3000;
    while (!DeleteFileA(child)) {
        DWORD error = GetLastError();
        if (error == ERROR_FILE_NOT_FOUND)
            break;
        if (GetTickCount64() >= deadline) {
            fprintf(stderr, "Cannot remove process fixture: Win32 %lu\n", error);
            abort();
        }
        Sleep(25);
    }
    assert(RemoveDirectoryA(scratch));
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

static void check_tcp_group(int v6) {
    ST_PACKET_BATCH b = {0};
    UINT header = v6 ? 40 : 20, length = header + 20;
    UINT addr_bytes = 3 * sizeof(WINDIVERT_ADDRESS);
    for (UINT i = 0; i < 3; ++i) {
        unsigned char *p = b.bytes + i * length;
        p[0] = v6 ? 0x60 : 0x45;
        p[v6 ? 5 : 3] = v6 ? 20 : 40;
        p[v6 ? 6 : 9] = IPPROTO_TCP;
        p[header-1] = 2;
        p[header] = 123;
        p[header+2] = 1; p[header+3] = 187;
        p[header+12] = 0x50; p[header+13] = 0x10;
        b.addr[i].Outbound = TRUE;
        b.addr[i].IPv6 = v6;
        b.addr[i].Timestamp = 100;
    }
    assert(!st_batch_split(&b, 3 * length - 1, addr_bytes));
    assert(!st_batch_split(&b, 3 * length, addr_bytes - 1));
    assert(!st_batch_split(&b, 3 * length, 2 * sizeof(WINDIVERT_ADDRESS)));
    assert(!b.count);
    assert(st_batch_split(&b, 3 * length, addr_bytes));
    b.next = 1;
    assert(st_tcp_group_end(&b, 100) == 3);
    assert(st_tcp_group_end(&b, 101) == 1);
    b.addr[2].Timestamp = 99;
    assert(st_tcp_group_end(&b, 100) == 2);
    b.addr[2].Timestamp = 100;
    b.addr[1].Network.IfIdx = 2;
    assert(st_tcp_group_end(&b, 100) == 1);
    b.addr[1].Network.IfIdx = 0;
    b.addr[1].Loopback = TRUE;
    assert(st_tcp_group_end(&b, 100) == 1);
    b.addr[1].Loopback = FALSE;
    unsigned char *second = b.bytes + length;
    const UINT boundaries[] = {v6 ? 8u : 12u, header-1, header, header+3, header+7, header+12,
                               v6 ? 6u : 9u, v6 ? 6u : 7u};
    for (UINT i = 0; i < sizeof(boundaries)/sizeof(boundaries[0]); ++i) {
        second[boundaries[i]] ^= 0x10;
        assert(st_tcp_group_end(&b, 100) == 1);
        second[boundaries[i]] ^= 0x10;
    }
    for (UINT flag = 1; flag <= 4; flag <<= 1) {
        second[header+13] = (unsigned char)(0x10 | flag);
        assert(st_tcp_group_end(&b, 100) == 1);
    }
    second[header+13] = 0x10;
    assert(st_tcp_group_end(&b, 100) == 3);
    for (UINT i = 0; i < 3; ++i) {
        b.bytes[i*length+header+2] = 0;
        b.bytes[i*length+header+3] = 53;
    }
    assert(st_tcp_group_end(&b, 100) == 1);
}

static void check_udp_retarget(UINT32 cfg) {
    UINT32 a=inet_addr("192.0.2.1"), b=inet_addr("192.0.2.2");
    UINT8 a6[16]={0x20,1,0x0d,0xb8,1}, b6[16]={0x20,1,0x0d,0xb8,2};
    for(int v6=0;v6<=1;++v6) {
        if(v6) add_connection_v6(23459,TRUE,a6,b6,443,cfg,123,1,0);
        else add_connection(23459,TRUE,a,b,443,cfg,123,1);
        assert(udp_flow_validate(23459,v6,b,b6,443));
        assert(!udp_flow_validate(23459,v6,b,b6,8443));
        assert(!is_connection_tracked(23459,TRUE,v6));
        if(v6) add_connection_v6(23459,TRUE,a6,b6,443,cfg,123,1,0);
        else add_connection(23459,TRUE,a,b,443,cfg,123,1);
        assert(!udp_flow_validate(23459,v6,a,a6,443));
        assert(!is_connection_tracked(23459,TRUE,v6));
    }
}

int main(int argc, char **argv) {
    if (argc == 3 && strcmp(argv[1], "--family-child") == 0) return family_child(argv[2]);
    check_dns_guard_filter();
    check_tcp_group(FALSE);
    check_tcp_group(TRUE);
    dns_cache_init();
    UINT32 cfg=ProxyBridge_AddProxyConfig(PROXY_TYPE_SOCKS5,"127.0.0.1",1080,"","",TRUE);
    check_proxy_loopback();
    assert(cfg);
    check_udp_retarget(cfg);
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
    check_process_family(cfg, secondary);
    assert(ProxyBridge_DisableRule(5));
    assert(ProxyBridge_AddRule("*","*","*","*",RULE_PROTOCOL_BOTH,RULE_ACTION_PROXY,cfg,FALSE));
    ProxyBridge_SetAllApps(TRUE);
    UINT8 unrelated6[16] = {0x20,1,0x0d,0xb8,0,0,0,0,0,0,0,0,0,0,0,2};
    assert(match_rule("new-app.exe",unknown,443,FALSE,&winner)==RULE_ACTION_PROXY && winner==cfg);
    assert(match_rule_v6("new-app.exe",unrelated6,443,TRUE,&winner)==RULE_ACTION_PROXY && winner==cfg);
    assert(match_rule_v6("new-app.exe",ip6,443,TRUE,&winner)==RULE_ACTION_DIRECT);
    assert(match_rule("client.exe",unknown,443,FALSE,&winner)==RULE_ACTION_DIRECT);
    assert(check_process_rule(0,0,known,443,TRUE,NULL,NULL)==RULE_ACTION_BLOCK);
    assert(check_process_rule_v6(ip6,0,ip6,443,TRUE,NULL,NULL)==RULE_ACTION_BLOCK);
    ProxyBridge_SetAllApps(FALSE);
    puts("PASS: native TCP/UDP and DNS routing, new child after rule activation, and all-app fallback.");
    return 0;
}
