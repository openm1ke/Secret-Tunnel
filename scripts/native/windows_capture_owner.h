// Internal API for a trusted keeper, not a standalone kill switch. The keeper
// retains the original NETWORK capture handle and defines the complete filter.
// Only this worker's duplicate and I/O belong to the engine. Shutdown would
// change the shared kernel context and must never be used on this path.
#ifndef ST_WINDOWS_CAPTURE_OWNER_H
#define ST_WINDOWS_CAPTURE_OWNER_H

static HANDLE st_capture_pending = INVALID_HANDLE_VALUE;
static HANDLE st_capture_stop = NULL;
static BOOL st_capture_shared = FALSE;

#include "st_tcp_batch.h"
typedef struct { HANDLE event; ST_PACKET_BATCH batch; } ST_CAPTURE_READER;

static BOOL st_capture_take(ST_PACKET_BATCH *b, void *packet, UINT capacity,
                            UINT *length, WINDIVERT_ADDRESS *address)
{
    UINT i = b->next++;
    *length = b->offset[i+1] - b->offset[i];
    if (*length > capacity) {
        SetLastError(ERROR_INSUFFICIENT_BUFFER);
        return FALSE;
    }
    memcpy(packet, b->bytes + b->offset[i], *length);
    *address = b->addr[i];
    return TRUE;
}

static HANDLE st_capture_open(const char *filter, WINDIVERT_LAYER layer, INT16 priority, UINT64 flags)
{
    if (st_capture_pending == INVALID_HANDLE_VALUE)
        return WinDivertOpen(filter, layer, priority, flags);
    HANDLE handle = st_capture_pending;
    st_capture_pending = INVALID_HANDLE_VALUE;
    st_capture_shared = TRUE;
    return handle;
}

static BOOL st_capture_recv(ST_CAPTURE_READER *reader, HANDLE handle,
                            void *packet, UINT capacity, UINT *length, WINDIVERT_ADDRESS *address)
{
    if (!st_capture_shared)
        return WinDivertRecv(handle, packet, capacity, length, address);
    if (WaitForSingleObject(st_capture_stop, 0) == WAIT_OBJECT_0) {
        SetLastError(ERROR_OPERATION_ABORTED);
        return FALSE;
    }
    ST_PACKET_BATCH *batch = &reader->batch;
    if (batch->next < batch->count)
        return st_capture_take(batch, packet, capacity, length, address);
    if (!reader->event) {
        reader->event = CreateEventW(NULL, TRUE, FALSE, NULL);
        if (!reader->event) return FALSE;
    }
    ResetEvent(reader->event);
    OVERLAPPED operation = {0};
    operation.hEvent = reader->event;
    UINT addr_bytes = sizeof(batch->addr);
    BOOL grouped = st_guard_enabled != 0;
    BOOL ok = WinDivertRecvEx(handle, grouped ? batch->bytes : packet, capacity, length, 0,
                               grouped ? batch->addr : address, grouped ? &addr_bytes : NULL, &operation);
    DWORD error = ok ? ERROR_SUCCESS : GetLastError();
    if (!ok && error == ERROR_IO_PENDING) {
        HANDLE events[] = {st_capture_stop, reader->event};
        DWORD wait = WaitForMultipleObjects(2, events, FALSE, INFINITE);
        if (wait != WAIT_OBJECT_0 + 1)
            CancelIoEx(handle, &operation);
        // Even a cancellation request must complete before stack buffers or
        // OVERLAPPED are reused. It may race with successful packet delivery.
        DWORD received = 0;
        ok = GetOverlappedResult(handle, &operation, &received, TRUE);
        error = ok ? ERROR_SUCCESS : GetLastError();
        if (ok) *length = received;
    }
    if (WaitForSingleObject(st_capture_stop, 0) == WAIT_OBJECT_0) {
        SetLastError(ERROR_OPERATION_ABORTED);
        return FALSE;
    }
    if (ok && grouped) {
        if (!st_batch_split(batch, *length, addr_bytes)) {
            SetLastError(ERROR_INVALID_DATA);
            return FALSE;
        }
        return st_capture_take(batch, packet, capacity, length, address);
    }
    SetLastError(error);
    return ok;
}

static void st_capture_stop_readers(void)
{
    SetEvent(st_capture_stop);
    for (int i = 0; i < NUM_PACKET_THREADS; ++i) {
        if (packet_thread[i] && WaitForSingleObject(packet_thread[i], 8000) != WAIT_OBJECT_0) {
            // Continuing into DLL unload would leave threads executing freed
            // code. Never shut down the keeper's context as a recovery shortcut.
            log_message("Shared capture reader did not stop; terminating worker");
            TerminateProcess(GetCurrentProcess(), ERROR_TIMEOUT);
            abort();
        }
    }
}

static void st_capture_clear_stop(void)
{
    st_capture_shared = FALSE;
    if (st_capture_stop) CloseHandle(st_capture_stop);
    st_capture_stop = NULL;
}

// source is borrowed from the caller. A private, non-inheritable duplicate
// lives until Stop, so the caller may close its transferred duplicate at once.
// A trusted launcher must supply a NETWORK, priority +123, flags=0 handle whose
// filter includes every required relay tuple. We cannot recover its filter via
// WinDivertGetParam; this is deliberately not exposed to arbitrary IPC clients.
PROXYBRIDGE_API BOOL ProxyBridge_StartWithCapture(HANDLE source)
{
    if (running || st_capture_stop || !source || source == INVALID_HANDLE_VALUE) {
        SetLastError(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    UINT64 queue_time = 0;
    if (!WinDivertGetParam(source, WINDIVERT_PARAM_QUEUE_TIME, &queue_time))
        return FALSE;
    st_capture_stop = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!st_capture_stop) return FALSE;
    HANDLE duplicate = INVALID_HANDLE_VALUE;
    if (!DuplicateHandle(GetCurrentProcess(), source, GetCurrentProcess(),
                         &duplicate, 0, FALSE, DUPLICATE_SAME_ACCESS)) {
        DWORD error = GetLastError();
        st_capture_clear_stop();
        SetLastError(error);
        return FALSE;
    }
    st_capture_pending = duplicate;
    BOOL ok = ProxyBridge_Start();
    if (!ok) {
        DWORD error = GetLastError();
        if (st_capture_pending != INVALID_HANDLE_VALUE) {
            CloseHandle(st_capture_pending);
            st_capture_pending = INVALID_HANDLE_VALUE;
        }
        st_capture_clear_stop();
        SetLastError(error);
    }
    return ok;
}
#endif
