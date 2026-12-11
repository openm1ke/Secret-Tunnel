// Included by pb_process.c. Cache only process identities, never a route:
// both a profile update and a different destination may change the decision.
#define ST_FAMILY_SLOTS 128

typedef struct {
    DWORD pid;
    FILETIME created;
    ULONGLONG checked;
    StProcessFamily family;
} StFamilyEntry;

static StFamilyEntry st_family_cache[ST_FAMILY_SLOTS];
static SRWLOCK st_family_lock = SRWLOCK_INIT;

static DWORD st_parent_pid(HANDLE snapshot, DWORD pid)
{
    PROCESSENTRY32W entry = {0};
    entry.dwSize = sizeof(entry);
    for (BOOL have = Process32FirstW(snapshot, &entry); have;
         have = Process32NextW(snapshot, &entry)) {
        if (entry.th32ProcessID == pid)
            return entry.th32ParentProcessID;
    }
    return 0;
}

static BOOL st_parent_image(DWORD pid, FILETIME *created, char *image)
{
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process)
        return FALSE;
    FILETIME exited, kernel, user;
    WCHAR name[MAX_PATH];
    DWORD length = MAX_PATH;
    BOOL found = GetProcessTimes(process, created, &exited, &kernel, &user)
        && QueryFullProcessImageNameW(process, 0, name, &length)
        && WideCharToMultiByte(CP_UTF8, 0, name, -1, image, MAX_PROCESS_NAME, NULL, NULL) > 0;
    CloseHandle(process);
    return found;
}

void st_read_process_family(DWORD pid, StProcessFamily *family)
{
    family->count = 0;
    FILETIME created;
    if (pid <= 4 || !st_creation_time(pid, &created))
        return;
    ULONGLONG now = GetTickCount64();
    StFamilyEntry *entry = &st_family_cache[(pid >> 2) % ST_FAMILY_SLOTS];
    AcquireSRWLockShared(&st_family_lock);
    BOOL cached = entry->pid == pid && CompareFileTime(&entry->created, &created) == 0
        && (entry->family.count || now - entry->checked < 1000);
    if (cached) {
        family->count = entry->family.count;
        memcpy(family->image, entry->family.image, family->count * MAX_PROCESS_NAME);
    }
    ReleaseSRWLockShared(&st_family_lock);
    if (cached)
        return;

    HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snapshot == INVALID_HANDLE_VALUE)
        return;
    DWORD current = pid;
    FILETIME current_created = created;
    while (family->count < ST_FAMILY_DEPTH) {
        DWORD parent = st_parent_pid(snapshot, current);
        FILETIME parent_created;
        if (parent <= 4 || parent == current
            || !st_parent_image(parent, &parent_created, family->image[family->count])
            || CompareFileTime(&parent_created, &current_created) > 0)
            break;
        ++family->count;
        current = parent;
        current_created = parent_created;
    }
    CloseHandle(snapshot);
    // The original process may have exited and its PID been reassigned while
    // reading the snapshot. Discard rather than associate the wrong process.
    FILETIME after;
    if (!st_creation_time(pid, &after) || CompareFileTime(&created, &after) != 0) {
        family->count = 0;
        return;
    }
    AcquireSRWLockExclusive(&st_family_lock);
    entry->pid = pid;
    entry->created = created;
    entry->checked = now;
    entry->family.count = family->count;
    memcpy(entry->family.image, family->image, family->count * MAX_PROCESS_NAME);
    ReleaseSRWLockExclusive(&st_family_lock);
}
