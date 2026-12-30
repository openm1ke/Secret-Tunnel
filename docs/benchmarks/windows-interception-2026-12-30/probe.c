#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <iphlpapi.h>
#include <stdio.h>
#include <stdlib.h>
#include "probe_impl.h"

// An earlier reply has passed the SOCKS header check. Which endpoint
// would the packet processor use to restore its source after retargeting?
static int retarget(BOOL v6) {
    UINT8 local[16], a[16], b[16], restored[16] = {0};
    int af = v6 ? AF_INET6 : AF_INET, width = v6 ? 16 : 4;
    UINT16 port = 0;
    ST_UDP_KEY first, second;
    if (InetPtonA(af, v6 ? "2001:db8::1" : "192.0.2.1", local) != 1 ||
        InetPtonA(af, v6 ? "2001:db8::2" : "192.0.2.2", a) != 1 ||
        InetPtonA(af, v6 ? "2001:db8::3" : "192.0.2.3", b) != 1) return 1;
    UINT32 src, dst, next, out = 0;
    memcpy(&src, local, 4); memcpy(&dst, a, 4); memcpy(&next, b, 4);
    if (v6) add_connection_v6(51000, TRUE, local, a, 443, 1, 123, 1, 0);
    else add_connection(51000, TRUE, src, dst, 443, 1, 123, 1);
    if (!st_udp_key(51000, v6, a, &first, 1) || !st_udp_current(&first, 1)) return 1;
    BOOL fast = udp_flow_validate(51000, v6, next, b, 8443);
    if (!fast) {
        printf("IPv%d fast=0 (requires classification)\n", v6 ? 6 : 4);
        return 0;
    }
    if (!st_udp_key(51000, v6, b, &second, 1)) return 1;
    BOOL still_current = st_udp_current(&first, 1);
    if (v6) {
        if (!get_connection_full_v6_x(51000, TRUE, restored, &port, NULL, NULL, NULL, 0)) return 1;
    } else {
        if (!get_connection(51000, TRUE, &out, &port)) return 1;
        memcpy(restored, &out, 4);
    }
    printf("IPv%d fast=1 generation_same=%d old_current=%d restore_B=%d\n",
           v6 ? 6 : 4, first.generation == second.generation, still_current,
           !memcmp(restored, b, width) && port == 8443);
    return 0;
}

static int bench(BOOL udp, BOOL v6) {
    LARGE_INTEGER start, end, freq;
    UINT8 ip[16] = {0};
    QueryPerformanceFrequency(&freq);
    printf("%s%d us/lookup:", udp ? "UDP" : "TCP", v6 ? 6 : 4);
    for (int k = -1; k < 5; ++k) {
        if (!owner_table_fetch(udp, v6 ? AF_INET6 : AF_INET)) return 1;
        DWORD rows = *(DWORD *)g_pidtbl_buf;
        QueryPerformanceCounter(&start);
        for (int i = 0; i < 500; ++i)
            st_guard_owner(v6, ip, 0, ip, 0, udp);
        QueryPerformanceCounter(&end);
        if (k >= 0) printf(" %.2f(%lu)", (end.QuadPart-start.QuadPart)*2000.0/freq.QuadPart, rows);
    }
    puts("");
    return 0;
}

int main(void) {
    return retarget(FALSE) || retarget(TRUE) || bench(FALSE, FALSE) ||
           bench(TRUE, FALSE) || bench(FALSE, TRUE) || bench(TRUE, TRUE);
}
