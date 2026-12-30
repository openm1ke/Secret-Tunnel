"""Keep original UDP flow identity in the strict Windows capture path."""
import argparse
import shutil
from pathlib import Path
from importlib.util import spec_from_file_location,module_from_spec

spec=spec_from_file_location('dns_patch',Path(__file__).with_name('patch-windows-dns.py'))
patch=module_from_spec(spec);spec.loader.exec_module(patch)
replace=patch.replace

def core(root):
    path=root/'pb_internal.h';source=path.read_text(encoding='utf-8-sig')
    source=replace(source,'#define FD_SETSIZE 128','#define FD_SETSIZE 1024')
    source=replace(source,'typedef struct CONNECTION_INFO {','typedef struct CONNECTION_INFO {\n    UINT64 st_generation;')
    source+='\nextern volatile LONG64 st_udp_pulse;\n'
    path.write_text(source,encoding='utf-8')
    path=root/'pb_conntrack.c';source=path.read_text(encoding='utf-8-sig')
    # A different peer may have a different routing rule. Evict before
    # classification so replies from the old association lose their generation.
    source=replace(source, '    if (c->last_activity < now && now - c->last_activity > UDP_REEVAL_IDLE_MS)\n    {',
        '''    if (!same || (c->last_activity < now && now - c->last_activity > UDP_REEVAL_IDLE_MS))
    {''')
    source=replace(source,'// Connection tracking:','__declspec(align(8)) static volatile LONG64 st_generation = 0;\n\n// Connection tracking:')
    source=replace(source,'    conn->src_port = src_port;','    conn->st_generation = (UINT64)InterlockedIncrement64(&st_generation);\n    conn->src_port = src_port;',count=2)
    source=replace(source,'            existing->is_ipv6 = FALSE;', '''            if (existing->pid != pid || existing->src_ip != src_ip || existing->orig_dest_ip != dest_ip ||
                existing->orig_dest_port != dest_port || existing->proxy_config_id != proxy_config_id)
                existing->st_generation = (UINT64)InterlockedIncrement64(&st_generation);
            existing->is_ipv6 = FALSE;''')
    source=replace(source,'            existing->is_ipv6 = TRUE;', '''            if (existing->pid != pid || memcmp(existing->src_ip6,src_ip6,16) || memcmp(existing->orig_dest_ip6,dest_ip6,16) ||
                existing->orig_dest_port != dest_port || existing->proxy_config_id != proxy_config_id ||
                existing->src_scope_id != ((src_ip6[0] == 0xfe && (src_ip6[1] & 0xc0) == 0x80) ? scope_id : 0))
                existing->st_generation = (UINT64)InterlockedIncrement64(&st_generation);
            existing->is_ipv6 = TRUE;''')
    path.write_text(source,encoding='utf-8')
    path=root/'ProxyBridge.c';source=path.read_text(encoding='utf-8-sig')
    source=replace(source,'    if (st_guard_enabled) QueryPerformanceCounter(&st_guard_epoch);',
        '    if (st_guard_enabled) { InterlockedExchange64(&st_udp_pulse,0); QueryPerformanceCounter(&st_guard_epoch); }')
    source+='''
PROXYBRIDGE_API BOOL ProxyBridge_GuardHealthy(void) {
    if (!running || !st_guard_enabled || !udp_relay_thread || !proxy_thread) return FALSE;
    if (WaitForSingleObject(udp_relay_thread,0)!=WAIT_TIMEOUT ||
        WaitForSingleObject(proxy_thread,0)!=WAIT_TIMEOUT) return FALSE;
    for (int i=0;i<NUM_PACKET_THREADS;++i)
        if (!packet_thread[i] || WaitForSingleObject(packet_thread[i],0)!=WAIT_TIMEOUT) return FALSE;
    ULONGLONG pulse=(ULONGLONG)InterlockedCompareExchange64(&st_udp_pulse,0,0);
    return pulse && GetTickCount64()-pulse < 2000;
}
'''
    path.write_text(source,encoding='utf-8')
    shutil.copyfile(Path(__file__).with_name('native')/'windows_udp_flows.h',root/'st_udp_flows.h')
    path=root/'pb_relay.c';source=path.read_text(encoding='utf-8-sig')
    source=replace(source,'DWORD WINAPI udp_relay_server(LPVOID arg)','static DWORD WINAPI st_legacy_udp_relay_server(LPVOID arg)')
    source+='\n#include "st_udp_flows.h"\nDWORD WINAPI udp_relay_server(LPVOID arg) {\n    return st_guard_enabled ? st_udp_server(arg) : st_legacy_udp_relay_server(arg);\n}\n'
    path.write_text(source,encoding='utf-8')

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('path',type=Path)
    core(parser.parse_args().path)
