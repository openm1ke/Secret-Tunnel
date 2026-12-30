// Strict mode owns a SOCKS UDP association per original flow. SOCKS replies
// contain the remote endpoint, but no original local port; sharing one socket
// cannot distinguish two clients of the same endpoint without reading payloads.
#define ST_UDP_FLOWS 256
#define ST_UDP_PENDING 4
#define ST_UDP_PENDING_BYTES 65536
__declspec(align(8)) volatile LONG64 st_udp_pulse = 0;
typedef char st_udp_fd_capacity[(FD_SETSIZE >= ST_UDP_FLOWS * 2 + 2) ? 1 : -1];

typedef struct ST_UDP_KEY {
    UINT64 generation;
    UINT32 proxy, pid, scope;
    UINT16 family, local_port, remote_port;
    UINT8 local[16], remote[16];
} ST_UDP_KEY;
typedef struct ST_UDP_PACKET { char *bytes; int length; } ST_UDP_PACKET;
typedef struct ST_UDP_FLOW {
    ST_UDP_KEY key;
    SOCKET control, data;
    DWORD socket_owner;
    int phase, offset, queued, pending_bytes;
    ULONGLONG touched, deadline;
    unsigned char handshake[10];
    ST_UDP_PACKET pending[ST_UDP_PENDING];
} ST_UDP_FLOW;

static BOOL st_udp_key(UINT16 port, BOOL ipv6, const void *peer, ST_UDP_KEY *key, int bytes)
{
    BOOL found = FALSE;
    memset(key, 0, sizeof(*key));
    AcquireSRWLockShared(&lock);
    for (CONNECTION_INFO *c = connection_hash_table[port % CONNECTION_HASH_SIZE]; c; c = c->next) {
        if (c->src_port != port || !c->is_udp || !!c->is_ipv6 != !!ipv6 || !c->is_tracked) continue;
        const void *remote = ipv6 ? (const void *)c->orig_dest_ip6 : (const void *)&c->orig_dest_ip;
        static const UINT8 loop6[16] = {0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1};
        BOOL loop = ipv6 ? memcmp(peer, loop6, 16) == 0 : ((const UINT8 *)peer)[0] == 127;
        if (!loop && memcmp(peer, remote, ipv6 ? 16 : 4) != 0) break;
        key->generation = c->st_generation; key->proxy = c->proxy_config_id; key->pid = c->pid;
        key->scope = c->src_scope_id; key->family = ipv6 ? 6 : 4;
        key->local_port = port; key->remote_port = c->orig_dest_port;
        memcpy(key->remote, remote, ipv6 ? 16 : 4);
        memcpy(key->local, ipv6 ? (const void *)c->src_ip6 : (const void *)&c->src_ip, ipv6 ? 16 : 4);
        InterlockedExchange64((volatile LONG64 *)&c->last_activity, (LONG64)GetTickCount64());
        InterlockedExchangeAdd64(&c->up_bytes, bytes);
        found = TRUE; break;
    }
    ReleaseSRWLockShared(&lock);
    return found;
}
static BOOL st_udp_current(const ST_UDP_KEY *key, int bytes)
{
    BOOL found = FALSE;
    AcquireSRWLockShared(&lock);
    for (CONNECTION_INFO *c = connection_hash_table[key->local_port % CONNECTION_HASH_SIZE]; c; c = c->next) {
        if (c->src_port == key->local_port && c->is_udp && c->is_tracked && c->st_generation == key->generation &&
            c->proxy_config_id == key->proxy && c->pid == key->pid &&
            !!c->is_ipv6 == (key->family == 6)) {
            // A maintenance check must not renew an idle port mapping.
            if (bytes) {
                InterlockedExchange64((volatile LONG64 *)&c->last_activity, (LONG64)GetTickCount64());
                InterlockedExchangeAdd64(&c->down_bytes, bytes);
            }
            found = TRUE; break;
        }
    }
    ReleaseSRWLockShared(&lock);
    return found;
}
static void st_udp_close(ST_UDP_FLOW *flow)
{
    if (flow->phase) {
        if (flow->control != INVALID_SOCKET) closesocket(flow->control);
        if (flow->data != INVALID_SOCKET) closesocket(flow->data);
        for (int i = 0; i < flow->queued; ++i) free(flow->pending[i].bytes);
    }
    memset(flow, 0, sizeof(*flow));
}
static BOOL st_udp_would_block(void) { int e = WSAGetLastError(); return e == WSAEWOULDBLOCK || e == WSAEINPROGRESS; }
// The packet processor owns a different reusable IP Helper buffer. Never use
// that shared scratch storage from the UDP thread: it can be reallocated there.
static void *st_udp_owner_table(BOOL ipv6)
{
    DWORD length=0;
    if(GetExtendedUdpTable(NULL,&length,FALSE,ipv6?AF_INET6:AF_INET,UDP_TABLE_OWNER_PID,0)!=ERROR_INSUFFICIENT_BUFFER)return NULL;
    void *table=NULL;
    for(int retry=0;retry<4;++retry) {
        length+=length/4+4096;free(table);table=malloc(length);if(!table)return NULL;
        DWORD result=GetExtendedUdpTable(table,&length,FALSE,ipv6?AF_INET6:AF_INET,UDP_TABLE_OWNER_PID,0);
        if(result==NO_ERROR)return table;
        if(result!=ERROR_INSUFFICIENT_BUFFER)break;
    }
    free(table);return NULL;
}
static DWORD st_udp_table_owner(void *table,const ST_UDP_KEY *key)
{
    DWORD owner=0;
    if(!table)return 0;
    for(DWORD j=0;j<*(DWORD *)table;++j) {
        DWORD candidate=0;static const UINT8 zero[16]={0};
        if(key->family==6) {
            MIB_UDP6ROW_OWNER_PID *r=&((MIB_UDP6TABLE_OWNER_PID *)table)->table[j];
            if(ntohs((UINT16)r->dwLocalPort)==key->local_port &&
                (!memcmp(r->ucLocalAddr,zero,16)||!memcmp(r->ucLocalAddr,key->local,16)))candidate=r->dwOwningPid;
        } else {
            MIB_UDPROW_OWNER_PID *r=&((MIB_UDPTABLE_OWNER_PID *)table)->table[j];
            UINT32 local;memcpy(&local,key->local,4);
            if(ntohs((UINT16)r->dwLocalPort)==key->local_port &&
                (!r->dwLocalAddr || r->dwLocalAddr==local))candidate=r->dwOwningPid;
        }
        if(candidate) {if(owner && owner!=candidate)return 0;owner=candidate;}
    }
    return owner;
}
static void st_udp_prune_closed(ST_UDP_FLOW *flows, BOOL ipv6)
{
    int first=0;
    while(first<ST_UDP_FLOWS && (!flows[first].phase || (flows[first].key.family==6)!=!!ipv6)) ++first;
    if(first==ST_UDP_FLOWS)return;
    void *table=st_udp_owner_table(ipv6);if(!table)return;
    for(int i=first;i<ST_UDP_FLOWS;++i) {
        ST_UDP_FLOW *f=&flows[i];if(!f->phase || (f->key.family==6)!=!!ipv6)continue;
        if(st_udp_table_owner(table,&f->key)!=f->socket_owner)st_udp_close(f);
    }
    free(table);
}
static BOOL st_udp_begin(ST_UDP_FLOW *flow, const ST_UDP_KEY *key)
{
    PROXY_CONFIG *cfg = find_proxy_config(key->proxy);
    if (!cfg || cfg->type != PROXY_TYPE_SOCKS5 || strcmp(cfg->host,"127.0.0.1") || cfg->username[0] || cfg->password[0]) return FALSE;
    memset(flow, 0, sizeof(*flow)); flow->key = *key; flow->phase = 1;
    flow->control = flow->data = INVALID_SOCKET;
    void *owners=st_udp_owner_table(key->family==6);
    flow->socket_owner=st_udp_table_owner(owners,key);free(owners);
    if(flow->socket_owner<=4){st_udp_close(flow);return FALSE;}
    flow->touched = GetTickCount64(); flow->deadline = flow->touched + 3000;
    flow->control = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (flow->control == INVALID_SOCKET) { st_udp_close(flow); return FALSE; }
    u_long nonblocking = 1;
    if (ioctlsocket(flow->control, FIONBIO, &nonblocking)) { st_udp_close(flow); return FALSE; }
    struct sockaddr_in proxy = {0}; proxy.sin_family = AF_INET;
    proxy.sin_addr.s_addr = htonl(INADDR_LOOPBACK); proxy.sin_port = htons(cfg->port);
    if (connect(flow->control, (struct sockaddr *)&proxy, sizeof(proxy)) && !st_udp_would_block()) {
        st_udp_close(flow); return FALSE;
    }
    return TRUE;
}
static void st_udp_enqueue(ST_UDP_FLOW *flow, const char *packet, int length)
{
    int head = flow->key.family == 6 ? 22 : 10;
    if (length > MAXBUF - head || flow->queued == ST_UDP_PENDING || flow->pending_bytes + length + head > ST_UDP_PENDING_BYTES) return;
    char *bytes = (char *)calloc(1, (size_t)length + head);
    if (!bytes) return;
    bytes[3] = flow->key.family == 6 ? SOCKS5_ATYP_IPV6 : SOCKS5_ATYP_IPV4;
    memcpy(bytes + 4, flow->key.remote, head - 6);
    bytes[head - 2] = (char)(flow->key.remote_port >> 8); bytes[head - 1] = (char)flow->key.remote_port;
    memcpy(bytes + head, packet, length);
    flow->pending[flow->queued++] = (ST_UDP_PACKET){bytes, length + head};
    flow->pending_bytes += length + head; flow->touched = GetTickCount64();
}
static BOOL st_udp_handshake(ST_UDP_FLOW *f, fd_set *reads, fd_set *writes, fd_set *errors)
{
    if (FD_ISSET(f->control, errors)) return FALSE;
    if (f->phase == 1 && FD_ISSET(f->control, writes)) {
        int error = 0, length = sizeof(error);
        if (getsockopt(f->control, SOL_SOCKET, SO_ERROR, (char *)&error, &length) || error) return FALSE;
        f->handshake[0]=5; f->handshake[1]=1; f->handshake[2]=0; f->phase=2; f->offset=0;
    }
    if ((f->phase == 2 || f->phase == 4) && FD_ISSET(f->control, writes)) {
        int target = f->phase == 2 ? 3 : 10;
        int n = send(f->control, (char *)f->handshake + f->offset, target - f->offset, 0);
        if (n <= 0) return n == SOCKET_ERROR && st_udp_would_block();
        f->offset += n;
        if (f->offset == target) { ++f->phase; f->offset=0; }
    }
    if ((f->phase == 3 || f->phase == 5) && FD_ISSET(f->control, reads)) {
        int target = f->phase == 3 ? 2 : 10;
        int n = recv(f->control, (char *)f->handshake + f->offset, target - f->offset, 0);
        if (n <= 0) return n == SOCKET_ERROR && st_udp_would_block();
        f->offset += n;
        if (f->offset == target && f->phase == 3) {
            if (f->handshake[0] != 5 || f->handshake[1] != 0) return FALSE;
            memset(f->handshake,0,10); f->handshake[0]=5; f->handshake[1]=3; f->handshake[3]=1;
            f->phase=4; f->offset=0;
        } else if (f->offset == target) {
            if (f->handshake[0]!=5 || f->handshake[1] || f->handshake[2] || f->handshake[3]!=1) return FALSE;
            struct sockaddr_in relay={0}; relay.sin_family=AF_INET;
            memcpy(&relay.sin_addr,f->handshake+4,4); memcpy(&relay.sin_port,f->handshake+8,2);
            if (!relay.sin_addr.s_addr) relay.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
            if (((const UINT8 *)&relay.sin_addr)[0]!=127 || !relay.sin_port) return FALSE;
            f->data=socket(AF_INET,SOCK_DGRAM,IPPROTO_UDP);
            u_long nonblocking=1;
            if (f->data==INVALID_SOCKET || ioctlsocket(f->data,FIONBIO,&nonblocking) ||
                connect(f->data,(struct sockaddr *)&relay,sizeof(relay))) return FALSE;
            configure_udp_socket(f->data,262144,0);
            f->phase=6;
        }
    }
    if (f->phase==6 && FD_ISSET(f->control,reads)) {
        char byte; int n=recv(f->control,&byte,1,0);
        if (n>=0 || !st_udp_would_block()) return FALSE;
    }
    return TRUE;
}
static void st_udp_reply(ST_UDP_FLOW *f, unsigned char *packet, int length)
{
    int head=f->key.family==6 ? 22 : 10;
    if (length<head || packet[0] || packet[1] || packet[2] ||
        packet[3]!=(f->key.family==6 ? SOCKS5_ATYP_IPV6 : SOCKS5_ATYP_IPV4) ||
        memcmp(packet+4,f->key.remote,head-6) ||
        (((UINT16)packet[head-2]<<8)|packet[head-1])!=f->key.remote_port ||
        !st_udp_current(&f->key,length-head)) return;
    if (f->key.family==4) {
        struct sockaddr_in target={0}; target.sin_family=AF_INET; target.sin_port=htons(f->key.local_port);
        memcpy(&target.sin_addr,f->key.local,4);
        sendto(udp_relay_socket,(char *)packet+head,length-head,0,(struct sockaddr *)&target,sizeof(target));
    } else if (udp_relay_socket6!=INVALID_SOCKET) {
        struct sockaddr_in6 target={0}; target.sin6_family=AF_INET6; target.sin6_port=htons(f->key.local_port);
        target.sin6_scope_id=f->key.scope; memcpy(&target.sin6_addr,f->key.local,16);
        sendto(udp_relay_socket6,(char *)packet+head,length-head,0,(struct sockaddr *)&target,sizeof(target));
    }
    f->touched=GetTickCount64();
}
static SOCKET st_udp_listener(BOOL ipv6)
{
    SOCKET socket_handle=socket(ipv6?AF_INET6:AF_INET,SOCK_DGRAM,IPPROTO_UDP);
    if (socket_handle==INVALID_SOCKET) return INVALID_SOCKET;
    BOOL exclusive=TRUE;
    if(setsockopt(socket_handle,SOL_SOCKET,SO_EXCLUSIVEADDRUSE,(char *)&exclusive,sizeof(exclusive))) {
        closesocket(socket_handle);return INVALID_SOCKET;
    }
    u_long nonblocking=1;
    if (ioctlsocket(socket_handle,FIONBIO,&nonblocking)) {closesocket(socket_handle);return INVALID_SOCKET;}
    configure_udp_socket(socket_handle,262144,0);
    int result;
    if (ipv6) {
        int only=1;setsockopt(socket_handle,IPPROTO_IPV6,IPV6_V6ONLY,(char *)&only,sizeof(only));
        struct sockaddr_in6 address={0};address.sin6_family=AF_INET6;address.sin6_port=htons(LOCAL_UDP_RELAY_PORT);
        result=bind(socket_handle,(struct sockaddr *)&address,sizeof(address));
    } else {
        struct sockaddr_in address={0};address.sin_family=AF_INET;address.sin_port=htons(LOCAL_UDP_RELAY_PORT);
        result=bind(socket_handle,(struct sockaddr *)&address,sizeof(address));
    }
    if (result) {closesocket(socket_handle);return INVALID_SOCKET;} return socket_handle;
}
static DWORD WINAPI st_udp_server(LPVOID arg)
{
    (void)arg;WSADATA wsa;
    if (WSAStartup(MAKEWORD(2,2),&wsa)) return 1;
    ST_UDP_FLOW *flows=(ST_UDP_FLOW *)calloc(ST_UDP_FLOWS,sizeof(ST_UDP_FLOW));
    udp_relay_socket=st_udp_listener(FALSE);udp_relay_socket6=st_udp_listener(TRUE);
    if (!flows || udp_relay_socket==INVALID_SOCKET) goto done;
    unsigned char packet[MAXBUF];ULONGLONG next_prune=GetTickCount64()+1000;
    int failures=0;
    while (running) {
        if(GetTickCount64()>=next_prune) {
            st_udp_prune_closed(flows,FALSE);st_udp_prune_closed(flows,TRUE);
            next_prune=GetTickCount64()+1000;
        }
        fd_set reads,writes,errors;FD_ZERO(&reads);FD_ZERO(&writes);FD_ZERO(&errors);
        FD_SET(udp_relay_socket,&reads);if(udp_relay_socket6!=INVALID_SOCKET)FD_SET(udp_relay_socket6,&reads);
        ULONGLONG now=GetTickCount64();
        for(int i=0;i<ST_UDP_FLOWS;++i) {
            ST_UDP_FLOW *f=&flows[i];if(!f->phase)continue;
            if((f->phase<6 && now>=f->deadline) || now-f->touched>60000 || !st_udp_current(&f->key,0)) {st_udp_close(f);continue;}
            FD_SET(f->control,&errors);
            if(f->phase==1 || f->phase==2 || f->phase==4)FD_SET(f->control,&writes);else FD_SET(f->control,&reads);
            if(f->phase==6) {FD_SET(f->data,&reads);if(f->queued)FD_SET(f->data,&writes);}
        }
        // The listener still wakes immediately on a new datagram. Stay well
        // inside Guard's two-second heartbeat even with no associations.
        struct timeval timeout={0,errors.fd_count ? 50000 : 500000};
        int ready=select(0,&reads,&writes,&errors,&timeout);
        if(ready==SOCKET_ERROR) {
            if(++failures>=10)break;
            Sleep(50);
            continue;
        }
        failures=0;
        InterlockedExchange64(&st_udp_pulse,(LONG64)GetTickCount64());
        if(!ready)continue;
        // Consume readiness before allocating any replacement sockets: Windows
        // may recycle a closed SOCKET value that is still in this snapshot.
        for(int i=0;i<ST_UDP_FLOWS;++i) {
            ST_UDP_FLOW *f=&flows[i];if(!f->phase)continue;
            BOOL was_ready=f->phase==6;
            if(!st_udp_handshake(f,&reads,&writes,&errors)) {st_udp_close(f);continue;}
            if(f->phase!=6)continue;
            if(f->queued && (!was_ready || FD_ISSET(f->data,&writes))) {
                ST_UDP_PACKET *p=&f->pending[0];int sent=send(f->data,p->bytes,p->length,0);
                if(sent==p->length) {f->pending_bytes-=p->length;free(p->bytes);--f->queued;memmove(f->pending,f->pending+1,f->queued*sizeof(*p));}
                else if(sent!=SOCKET_ERROR || !st_udp_would_block()) {st_udp_close(f);continue;}
            }
            if(was_ready && FD_ISSET(f->data,&reads)) {
                for(int n=0;n<16;++n) {int got=recv(f->data,(char *)packet,sizeof(packet),0);
                    if(got<0) {if(!st_udp_would_block())st_udp_close(f);break;}
                    st_udp_reply(f,packet,got);
                }
            }
        }
        for(int family=0;family<2;++family) {
            SOCKET listener=family?udp_relay_socket6:udp_relay_socket;
            if(listener==INVALID_SOCKET || !FD_ISSET(listener,&reads))continue;
            for(int n=0;n<32;++n) {
                struct sockaddr_storage from={0};int size=sizeof(from);
                int got=recvfrom(listener,(char *)packet,sizeof(packet),0,(struct sockaddr *)&from,&size);
                if(got<0)break;
                ST_UDP_KEY key;
                UINT16 port=ntohs(family?((struct sockaddr_in6 *)&from)->sin6_port:((struct sockaddr_in *)&from)->sin_port);
                const void *peer=family?(const void *)&((struct sockaddr_in6 *)&from)->sin6_addr:(const void *)&((struct sockaddr_in *)&from)->sin_addr;
                if(!st_udp_key(port,family,peer,&key,got))continue;
                ST_UDP_FLOW *match=NULL,*empty=NULL;
                for(int i=0;i<ST_UDP_FLOWS;++i) {if(!flows[i].phase) {if(!empty)empty=&flows[i];}
                    else if(!memcmp(&flows[i].key,&key,sizeof(key))) {match=&flows[i];break;}}
                if(!match && empty && st_udp_begin(empty,&key))match=empty;
                if(match)st_udp_enqueue(match,(char *)packet,got);
            }
        }
    }
done:
    if(flows) {for(int i=0;i<ST_UDP_FLOWS;++i)st_udp_close(&flows[i]);free(flows);}
    if(udp_relay_socket!=INVALID_SOCKET)closesocket(udp_relay_socket);
    if(udp_relay_socket6!=INVALID_SOCKET)closesocket(udp_relay_socket6);
    udp_relay_socket=udp_relay_socket6=INVALID_SOCKET;WSACleanup();return 0;
}
