// The launcher owns a newly spawned child and duplicates a handle into it.
// Read that value only from the child's private stdin pipe, never a public
// named pipe, socket, profile field or command-line handle value.
static BOOL st_cli_strict = FALSE;
static BOOL st_cli_read_handle(HANDLE input, uintptr_t *result, ULONGLONG deadline)
{
    uintptr_t value = 0; unsigned digits = 0;
    for (;;) {
        DWORD available = 0, read = 0; char ch;
        if (!PeekNamedPipe(input,NULL,0,NULL,&available,NULL) || GetTickCount64() >= deadline) return FALSE;
        if (!available) { Sleep(10); continue; }
        if (!ReadFile(input,&ch,1,&read,NULL) || read != 1) return FALSE;
        if (ch == '\n' && digits && value && value != UINTPTR_MAX) { *result = value; return TRUE; }
        if (ch < '0' || ch > '9' || ++digits > 20 || value > (UINTPTR_MAX-(uintptr_t)(ch-'0'))/10) return FALSE;
        value = value*10+(uintptr_t)(ch-'0');
    }
}
static BOOL st_cli_start(BOOL transferred_capture)
{
    if (!transferred_capture) return g_Start();
    typedef BOOL (*StartWithCapture)(HANDLE);
    StartWithCapture start = (StartWithCapture)GetProcAddress(g_hDll, "ProxyBridge_StartWithCapture");
    if (!start) {
        fprintf(stderr, "ERROR: Shared capture is unsupported; refusing standalone fallback.\n");
        return FALSE;
    }
    HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
    if (GetFileType(input) != FILE_TYPE_PIPE) {
        fprintf(stderr, "ERROR: Shared capture requires a private stdin pipe.\n");
        return FALSE;
    }
    ULONGLONG deadline = GetTickCount64() + 10000;
    uintptr_t value = 0;
    unsigned digits = 0;
    for (;;) {
        DWORD available = 0, read = 0;
        char ch;
        if (!PeekNamedPipe(input, NULL, 0, NULL, &available, NULL)) break;
        if (GetTickCount64() >= deadline) break;
        if (!available) { Sleep(10); continue; }
        if (!ReadFile(input, &ch, 1, &read, NULL) || read != 1) break;
        if (ch == '\n' && digits && value && value != UINTPTR_MAX) {
            HANDLE transferred = (HANDLE)value;
            if (st_cli_strict) {
                typedef BOOL (*SetStrict)(BOOL);
                SetStrict configure = (SetStrict)GetProcAddress(g_hDll, "ProxyBridge_SetStrictGuard");
                uintptr_t lease = 0;
                if (!configure || !configure(TRUE) || !st_cli_read_handle(input,&lease,deadline)) return FALSE;
                // Both leases survive an unexpected supervisor loss. Do not
                // close this DROP duplicate until the worker process exits.
                printf("ST_GUARD_LEASED\n"); fflush(stdout);
                // The keeper persists our identity before activation. Once
                // leased, EOF means hold protection, never timed fail-open.
                for (;;) {
                    DWORD available = 0, read = 0; char activate = 0;
                    if (PeekNamedPipe(input,NULL,0,NULL,&available,NULL) && available &&
                        ReadFile(input,&activate,1,&read,NULL) && read == 1) {
                        if (activate != 'a') return FALSE;
                        break;
                    }
                    Sleep(50);
                }
            }
            BOOL ok = start(transferred);
            DWORD error = GetLastError();
            CloseHandle(transferred);
            SetLastError(error);
            return ok;
        }
        if (ch < '0' || ch > '9' || ++digits > 20 ||
            value > (UINTPTR_MAX - (uintptr_t)(ch - '0')) / 10) break;
        value = value * 10 + (uintptr_t)(ch - '0');
    }
    fprintf(stderr, "ERROR: Missing or invalid shared capture transfer.\n");
    SetLastError(ERROR_INVALID_DATA);
    return FALSE;
}
