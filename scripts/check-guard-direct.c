// Exercise the generated DIRECT path without installing a filter or injecting
// packets. Replace just the OS owner lookup and the final WinDivert send.
#include "pb_internal.h"
#include <assert.h>

static DWORD owner;
static UINT lookups, sends;

static DWORD test_owner(BOOL ipv6, const void *src, UINT16 lp, const void *dst, UINT16 rp, BOOL udp) {
    ++lookups;
    assert(!udp && lp == 18000 && rp == 443);
    return owner;
}

static BOOL test_send(HANDLE h, const void *pkt, UINT len, UINT *sent, UINT64 flags,
                      const WINDIVERT_ADDRESS *addr, UINT size, LPOVERLAPPED ov) {
    ++sends;
    assert(size == 3 * sizeof(*addr));
    *sent = len;
    return TRUE;
}

#define WinDivertSendEx test_send
#define st_guard_owner test_owner
#include "ProxyBridge.c"
extern BOOL ProxyBridge_SetStrictGuard(BOOL);

static void check_owner_change(BOOL v6) {
    ST_PACKET_BATCH b = {0};
    UINT h = v6 ? 40 : 20, len = h + 25;
    for (UINT i = 0; i < 3; ++i) {
        b.addr[i].Outbound = TRUE;
        b.addr[i].IPv6 = v6;
        unsigned char *p = b.bytes + i * len;
        p[0] = v6 ? 0x60 : 0x45;
        p[v6 ? 5 : 3] = v6 ? 25 : 45;
        p[v6 ? 6 : 9] = IPPROTO_TCP;
        p[h-1] = 2;
        p[h] = 0x46; p[h+1] = 0x50; p[h+2] = 1; p[h+3] = 187;
        p[h+7] = (unsigned char)(i * 5); // Five payload bytes per segment.
        p[h+12] = 0x50; p[h+13] = 0x10;
    }
    assert(st_batch_split(&b, 3 * len, 3 * sizeof(b.addr[0])));
    // Keep the tuple identical. The real test process must match BLOCK.
    DWORD choices[] = {g_current_process_id, 0, 4, GetCurrentProcessId(), g_current_process_id};
    for (UINT i = 0; i < sizeof(choices)/sizeof(choices[0]); ++i) {
        lookups = sends = 0;
        owner = choices[i];
        b.next = 1;
        assert(st_send_direct_group(&b));
        assert(b.next == 3 && lookups == 1);
        assert(sends == (owner == g_current_process_id));
    }
}

int main(void) {
    dns_cache_init();
    assert(ProxyBridge_SetStrictGuard(TRUE));
    assert(ProxyBridge_AddRule("*", "*", "*", "*", RULE_PROTOCOL_BOTH, RULE_ACTION_BLOCK, 0, FALSE));
    g_current_process_id = GetCurrentProcessId() + 1;
    check_owner_change(FALSE);
    check_owner_change(TRUE);
    puts("PASS: IPv4/IPv6 grouped DIRECT rechecks ownership and honors BLOCK.");
    return 0;
}
