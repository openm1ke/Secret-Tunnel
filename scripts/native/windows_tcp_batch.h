// One completed NETWORK receive, owned by the single ordered packet thread.
// No authorization or packet data is carried into a later receive.
#ifndef ST_WINDOWS_TCP_BATCH_H
#define ST_WINDOWS_TCP_BATCH_H

#define ST_BATCH_MAX 16
typedef struct {
    WINDIVERT_ADDRESS addr[ST_BATCH_MAX];
    UINT offset[ST_BATCH_MAX + 1];
    UINT count, next;
    unsigned char bytes[MAXBUF];
} ST_PACKET_BATCH;

static BOOL st_batch_split(ST_PACKET_BATCH *b, UINT size, UINT addr_bytes)
{
    b->count = b->next = 0;
    if (!addr_bytes || addr_bytes > sizeof(b->addr) ||
        addr_bytes % sizeof(b->addr[0]) || size > sizeof(b->bytes)) return FALSE;
    UINT n = addr_bytes / sizeof(b->addr[0]), offset = 0;
    for (UINT i = 0; i < n; ++i) {
        b->offset[i] = offset;
        const unsigned char *p = b->bytes + offset;
        UINT left = size - offset, length;
        if (left < 20) return FALSE;
        if (p[0] >> 4 == 4) {
            length = ((UINT)p[2] << 8) | p[3];
            if ((p[0] & 15) < 5 || length < (p[0] & 15) * 4u) return FALSE;
        } else if (p[0] >> 4 == 6) {
            length = 40 + (((UINT)p[4] << 8) | p[5]);
        } else return FALSE;
        if (length > left) return FALSE;
        offset += length;
    }
    if (offset != size) return FALSE;
    b->offset[n] = size;
    b->count = n;
    return TRUE;
}

// Only adjacent, unmodified segments of one established flow can share a
// single final owner/rule check. Stop at every control or parsing boundary.
static UINT st_tcp_group_end(const ST_PACKET_BATCH *b, INT64 epoch)
{
    UINT next = b->next;
    if (!next || next >= b->count) return next;
    UINT start = next - 1;
    const WINDIVERT_ADDRESS *first = &b->addr[start];
    const unsigned char *base = b->bytes + b->offset[start];
    UINT header = first->IPv6 ? 40 : 20;
    UINT32 expected = 0;
    for (UINT i = start; i < b->count; ++i) {
        const WINDIVERT_ADDRESS *a = &b->addr[i];
        const unsigned char *p = b->bytes + b->offset[i];
        UINT length = b->offset[i+1] - b->offset[i];
        if (a->Timestamp < epoch || !a->Outbound || a->Loopback || a->Impostor ||
            a->Layer != WINDIVERT_LAYER_NETWORK || a->IPv6 != first->IPv6 ||
            a->Network.IfIdx != first->Network.IfIdx || a->Network.SubIfIdx != first->Network.SubIfIdx ||
            length < header + sizeof(WINDIVERT_TCPHDR)) break;
        if (a->IPv6) {
            if (p[0] >> 4 != 6 || p[6] != IPPROTO_TCP || memcmp(p+8, base+8, 32)) break;
        } else {
            if (p[0] != 0x45 || p[9] != IPPROTO_TCP || (p[6] & 0x3f) || p[7] ||
                memcmp(p+12, base+12, 8)) break;
        }
        WINDIVERT_TCPHDR tcp;
        memcpy(&tcp, p + header, sizeof(tcp));
        if (memcmp(p + header, base + header, 4) || !tcp.Ack || tcp.Syn || tcp.Fin || tcp.Rst ||
            tcp.HdrLength < 5 || header + tcp.HdrLength * 4u > length ||
            tcp.DstPort == htons(53) || (i != start && ntohl(tcp.SeqNum) != expected)) break;
        expected = ntohl(tcp.SeqNum) + (length - header - tcp.HdrLength * 4u);
        next = i + 1;
    }
    return next;
}
#endif
