"""Add opt-in final DIRECT enforcement for the isolated guard worker."""
import argparse
import shutil
from pathlib import Path
from importlib.util import spec_from_file_location, module_from_spec

spec = spec_from_file_location('capture_patch', Path(__file__).with_name('patch-windows-capture.py'))
capture = module_from_spec(spec)
spec.loader.exec_module(capture)
replace = capture.replace


def core(root):
    path = root / 'pb_internal.h'
    with path.open('a', encoding='utf-8') as out:
        out.write('\nextern volatile LONG st_guard_enabled;\nDWORD st_guard_owner(BOOL,const void*,UINT16,const void*,UINT16,BOOL);\nextern __declspec(thread) char st_webview_owner[MAX_PROCESS_NAME];\nBOOL st_find_webview_owner(DWORD,const char*,char*,DWORD);\n')
    header = Path(__file__).with_name('native') / 'windows_strict_owner.h'
    shutil.copyfile(header, root / 'st_strict_owner.h')
    with (root / 'pb_process.c').open('a', encoding='utf-8') as out:
        out.write('\n#include "st_strict_owner.h"\n')
    path = root / 'pb_rules.c'
    source = path.read_text(encoding='utf-8-sig')
    source = source.replace('if (g_proxy_config_count > 1)', 'if (g_proxy_config_count > 1 || st_guard_enabled)')
    source += '''
volatile LONG st_guard_enabled = 0;
PROXYBRIDGE_API BOOL ProxyBridge_SetStrictGuard(BOOL enabled) {
    if (running) return FALSE;
    InterlockedExchange(&st_guard_enabled, enabled ? 1 : 0);
    return TRUE;
}
'''
    # Uncertain ownership and unusable proxy settings are never direct exits.
    source = source.replace('if (pid == 0)\n        return RULE_ACTION_DIRECT;',
                            'if (pid == 0)\n        return (st_guard_enabled || st_all_apps) ? RULE_ACTION_BLOCK : RULE_ACTION_DIRECT;')
    source = source.replace('if (pid == 0) return RULE_ACTION_DIRECT;',
                            'if (pid == 0) return (st_guard_enabled || st_all_apps) ? RULE_ACTION_BLOCK : RULE_ACTION_DIRECT;')
    source = source.replace('if (!get_process_name_from_pid(pid, process_name, sizeof(process_name)))\n        return RULE_ACTION_DIRECT;',
                            'if (!get_process_name_from_pid(pid, process_name, sizeof(process_name)))\n        return (st_guard_enabled || st_all_apps) ? RULE_ACTION_BLOCK : RULE_ACTION_DIRECT;')
    source = source.replace('return RULE_ACTION_DIRECT;  // No proxy configured',
                            'return (st_guard_enabled || st_all_apps) ? RULE_ACTION_BLOCK : RULE_ACTION_DIRECT;  // No proxy configured')
    path.write_text(source, encoding='utf-8')
    path = root / 'ProxyBridge.c'
    source = path.read_text(encoding='utf-8-sig')
    shutil.copyfile(Path(__file__).with_name('native') / 'windows_proxy_loopback.h', root / 'st_proxy_loopback.h')
    source = replace(source, 'DWORD WINAPI packet_processor(LPVOID arg)',
                     '#include "st_proxy_loopback.h"\nDWORD WINAPI packet_processor(LPVOID arg)')
    source = replace(source, '        // Keep local resolvers local. Their external upstream is captured separately.', '''        // A retained worker can outlive the GUI listener PID. Bypass both
        // directions of this exact local transport before per-port PID/NAT state.
        if (st_proxy_loopback_tcp(&addr, ip_header, tcp_header)) {
            WinDivertSend(windivert_handle, packet, packet_len, NULL, &addr);
            continue;
        }
        // Keep local resolvers local. Their external upstream is captured separately.''')
    # DHCP's port-only DIRECT overrides are compatible defaults, not an
    # identity check. A selected application's ordinary UDP to those ports
    # must keep its PROXY decision in strict mode.
    source = replace(source,
        'if (action6u == RULE_ACTION_PROXY && (dp == 546 || dp == 547))',
        'if (!st_guard_enabled && action6u == RULE_ACTION_PROXY && (dp == 546 || dp == 547))')
    source = replace(source,
        'if (action == RULE_ACTION_PROXY && (dest_port == 67 || dest_port == 68))',
        'if (!st_guard_enabled && action == RULE_ACTION_PROXY && (dest_port == 67 || dest_port == 68))')
    source = replace(source, 'static BOOL pb_divert_send(HANDLE h, PVOID pkt, UINT len, const WINDIVERT_ADDRESS *addr)', '''
static BOOL st_guard_blocks_direct(PVOID packet, UINT length, const WINDIVERT_ADDRESS *address)
{
    if (!st_guard_enabled || !address->Outbound || address->Loopback) return FALSE;
    PWINDIVERT_IPHDR ip = NULL; PWINDIVERT_IPV6HDR ip6 = NULL;
    PWINDIVERT_TCPHDR tcp = NULL; PWINDIVERT_UDPHDR udp = NULL;
    WinDivertHelperParsePacket(packet,length,&ip,&ip6,NULL,NULL,NULL,&tcp,&udp,NULL,NULL,NULL,NULL);
    if ((!ip && !ip6) || (!tcp && !udp)) return TRUE;
    UINT16 local = ntohs(tcp ? tcp->SrcPort : udp->SrcPort);
    UINT16 remote = ntohs(tcp ? tcp->DstPort : udp->DstPort);
    const void *src = ip ? (const void *)&ip->SrcAddr : (const void *)ip6->SrcAddr;
    const void *dst = ip ? (const void *)&ip->DstAddr : (const void *)ip6->DstAddr;
    DWORD pid = st_guard_owner(ip6 != NULL, src, local, dst, remote, udp != NULL);
    if (pid <= 4) return TRUE; // Missing/kernel owner is not an application identity.
    if (pid == g_current_process_id) return FALSE;
    char image[MAX_PROCESS_NAME];
    if (!get_process_name_from_pid(pid, image, sizeof(image))) return TRUE;
    st_webview_owner[0] = 0;
    BOOL owner = st_find_webview_owner(pid,image,st_webview_owner,sizeof(st_webview_owner));
    if (!owner && _stricmp(extract_filename(image),"msedgewebview2.exe") == 0) return TRUE;
    UINT32 proxy = 0;
    st_match_family_begin(pid);
    RuleAction action = ip ? match_rule(image, ip->DstAddr, remote, udp != NULL, &proxy)
        : match_rule_v6(image,(const UINT8 *)ip6->DstAddr,remote,udp != NULL,&proxy);
    st_match_family_begin(0);
    st_webview_owner[0] = 0;
    if (action == RULE_ACTION_DIRECT) return FALSE;
    // A stale DIRECT owner/cache may have bypassed the redirect path. Drop this
    // packet and let the next retry derive a fresh owner, rather than leak it.
    if (ip) remove_cached_pid(ip->SrcAddr, local, udp != NULL);
    if (udp) udp_direct_reset(); else port_clear(local);
    return TRUE;
}
static BOOL pb_divert_send(HANDLE h, PVOID pkt, UINT len, const WINDIVERT_ADDRESS *addr)''')
    source = replace(source, '    if (st_system_dns_blocks_send(pkt, len, addr)) return TRUE;',
                     '    if (st_system_dns_blocks_send(pkt, len, addr) || st_guard_blocks_direct(pkt, len, addr)) return TRUE;')
    source = replace(source, 'DWORD WINAPI packet_processor(LPVOID arg)',
                     '''static LARGE_INTEGER st_guard_epoch = {0};

static BOOL st_send_direct_group(ST_PACKET_BATCH *batch)
{
    if (!st_guard_enabled || batch->next >= batch->count) return FALSE;
    UINT end = st_tcp_group_end(batch, st_guard_epoch.QuadPart);
    if (end == batch->next) return FALSE;
    UINT start = batch->next - 1;
    batch->next = end;
    unsigned char *first = batch->bytes + batch->offset[start];
    UINT first_length = batch->offset[start+1] - batch->offset[start];
    // The port bitmap is only a hint. Authorize the exact tuple after the
    // whole group has arrived. Never retry a rejected group as individual DIRECT.
    if (st_system_dns_blocks_send(first, first_length, &batch->addr[start]) ||
        st_guard_blocks_direct(first, first_length, &batch->addr[start])) return TRUE;
    UINT bytes = batch->offset[end] - batch->offset[start], sent = 0;
    if (!WinDivertSendEx(windivert_handle, first, bytes, &sent, 0,
                         &batch->addr[start], (end - start) * sizeof(batch->addr[0]), NULL) ||
        sent != bytes) {
        LONG n = InterlockedIncrement(&g_send_fail);
        if (n <= 10 || n % 500 == 0)
            log_message("WinDivertSendEx incomplete (%u/%u bytes, %ld failures)", sent, bytes, n);
    }
    return TRUE;
}

DWORD WINAPI packet_processor(LPVOID arg)''')
    # Both address families have already applied the SYN/FIN/RST bookkeeping.
    source = replace(source, '''                    if (was_direct)
                    {
                        WinDivertSend''', '''                    if (was_direct)
                    {
                        if (st_send_direct_group(&capture_reader.batch)) continue;
                        WinDivertSend''', count=2)
    source = replace(source, '            if (recv_fail_streak > 10)',
                     '''            // A live thread stuck retrying must not keep acknowledging Guard.
            if (st_guard_enabled && recv_fail_streak >= 1000) break;
            if (recv_fail_streak > 10)''')
    source = replace(source, '        recv_fail_streak = 0;',
                     '''        recv_fail_streak = 0;
        // A retained capture queue can outlive both its NAT table and the
        // original UDP socket owner. Never reclassify that backlog as DIRECT
        // using a port that a different application has since reused.
        if (st_guard_enabled && addr.Timestamp < st_guard_epoch.QuadPart) continue;''')
    source = replace(source, '''    for (int i = 0; i < NUM_PACKET_THREADS; i++)
    {
        packet_thread[i] = CreateThread''', '''    if (st_guard_enabled) QueryPerformanceCounter(&st_guard_epoch);
    for (int i = 0; i < NUM_PACKET_THREADS; i++)
    {
        packet_thread[i] = CreateThread''')
    path.write_text(source, encoding='utf-8')


def cli(path):
    source = path.read_text(encoding='utf-8-sig')
    source = replace(source, '    bool transferred_capture = false;',
                     '    bool transferred_capture = false;\n    bool strict_guard = false;')
    source = replace(source, '        else if (strcmp(argv[i], "--capture-stdin") == 0)', '''        else if (strcmp(argv[i], "--strict-guard") == 0)
        {
            strict_guard = true;
        }
        else if (strcmp(argv[i], "--capture-stdin") == 0)''')
    source = replace(source, '    if (!st_cli_start(transferred_capture))', '''    if (strict_guard && !transferred_capture) return 1;
    st_cli_strict = strict_guard;
    if (!st_cli_start(transferred_capture))''')
    source = replace(source, 'if ((pipe_ok && available > 0) || pipe_error == ERROR_BROKEN_PIPE)',
                     'if ((pipe_ok && available > 0) || (pipe_error == ERROR_BROKEN_PIPE && !strict_guard))')
    source = replace(source, '        // A byte from the parent requests stop; EOF also stops on parent exit.', '''        if (strict_guard && pipe_ok && available > 0) {
            char command = 0; DWORD read = 0;
            if (ReadFile(input, &command, 1, &read, NULL) && read == 1 && command == 'p') {
                typedef BOOL (*GuardHealthy)(void);
                GuardHealthy healthy = (GuardHealthy)GetProcAddress(g_hDll, "ProxyBridge_GuardHealthy");
                unsigned char sequence=0;
                if (PeekNamedPipe(input,NULL,0,NULL,&available,NULL) && available &&
                    ReadFile(input,&sequence,1,&read,NULL) && read==1 && healthy && healthy()) {
                    printf("ST_GUARD_PONG:%u\\n",(unsigned)sequence); fflush(stdout);
                }
                continue;
            }
        }
        // A byte from the parent requests stop; EOF also stops on parent exit.''')
    source = replace(source, '    SetConsoleCtrlHandler(ctrl_handler, TRUE);',
                     '    if (strict_guard) { printf("ST_GUARD_RUNNING\\n"); fflush(stdout); }\n    SetConsoleCtrlHandler(ctrl_handler, TRUE);')
    path.write_text(source, encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('path', type=Path)
    parser.add_argument('--cli', action='store_true')
    args = parser.parse_args()
    cli(args.path) if args.cli else core(args.path)
