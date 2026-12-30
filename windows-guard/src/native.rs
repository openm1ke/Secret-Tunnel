use super::*;
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    mem::{size_of, zeroed},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicPtr, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{Com::CoTaskMemFree, LibraryLoader::*, Pipes::*, Services::*, Threading::*, IO::*},
    UI::Shell::*,
};

#[cfg(not(feature = "qa"))]
const NAME: &str = "SecretTunnelGuard";
#[cfg(feature = "qa")]
const NAME: &str = "SecretTunnelGuardQa";
#[cfg(not(feature = "qa"))]
const DIRECTORY: &str = "Secret Tunnel Guard";
#[cfg(feature = "qa")]
const DIRECTORY: &str = "Secret Tunnel Guard QA";
const EXE: &str = "SecretTunnelGuard.exe";
const CLI: &str = "ProxyBridge_CLI.exe";
const PIPE_ACCESS_DUPLEX_: u32 = 3;
const SDDL: &str = "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
const PAYLOAD: &[&str] = &[
    CLI,
    "ProxyBridgeCore.dll",
    "WinDivert.dll",
    "WinDivert64.sys",
    "source-revision.txt",
    "LICENSE.ProxyBridge.txt",
    "LICENSE.WinDivert.txt",
];
// Matches the pinned native engine, including reverse relay traffic. The
// service, never an IPC client, owns this policy and these fixed relay ports.
const CAPTURE: &str = "not impostor and ((tcp and (outbound or loopback or tcp.DstPort == 34010 or tcp.SrcPort == 34010)) or (udp and (outbound or loopback or udp.DstPort == 34011 or udp.SrcPort == 34011 or udp.SrcPort == 53)))";
const DNS: &str = include_str!("../../src-tauri/src/windows_dns_filter.txt");
static OPTIONS: OnceLock<String> = OnceLock::new();
static STOP: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
#[cfg(feature = "qa")]
static FAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SCM: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn error(context: &str) -> String {
    format!("{context} (Win32 {})", unsafe { GetLastError() })
}
fn pipe_name() -> Vec<u16> {
    wide(format!(r"\\.\pipe\{NAME}.v1"))
}
struct Handle(HANDLE);
unsafe impl Send for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
struct ServiceHandle(SC_HANDLE);
impl Drop for ServiceHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseServiceHandle(self.0);
            }
        }
    }
}

pub fn installed_directory() -> Result<PathBuf, String> {
    unsafe {
        let mut path = null_mut();
        if SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut path) < 0 {
            return Err(error("Не найдена системная папка"));
        }
        let mut n = 0;
        while *path.add(n) != 0 {
            n += 1;
        }
        let result = PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(
            path, n,
        )))
        .join(DIRECTORY);
        CoTaskMemFree(path.cast());
        Ok(result)
    }
}
fn manager() -> Result<ServiceHandle, String> {
    let h = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) };
    if h.is_null() {
        Err(error("Нужны права администратора для службы защиты"))
    } else {
        Ok(ServiceHandle(h))
    }
}
fn open_service(access: u32) -> Result<Option<ServiceHandle>, String> {
    let m = manager()?;
    let h = unsafe { OpenServiceW(m.0, wide(NAME).as_ptr(), access) };
    if h.is_null() {
        if unsafe { GetLastError() } == ERROR_SERVICE_DOES_NOT_EXIST {
            Ok(None)
        } else {
            Err(error("Не удалось открыть службу защиты"))
        }
    } else {
        Ok(Some(ServiceHandle(h)))
    }
}
fn service_pid() -> Result<Option<u32>, String> {
    let Some(s) = open_service(SERVICE_QUERY_STATUS)? else {
        return Ok(None);
    };
    let mut status: SERVICE_STATUS_PROCESS = unsafe { zeroed() };
    let mut bytes = 0;
    if unsafe {
        QueryServiceStatusEx(
            s.0,
            SC_STATUS_PROCESS_INFO,
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut bytes,
        )
    } == 0
    {
        return Err(error("Не удалось проверить службу"));
    }
    Ok(
        (status.dwCurrentState != SERVICE_STOPPED && status.dwProcessId != 0)
            .then_some(status.dwProcessId),
    )
}
fn secure_path(path: &Path, directory: bool) -> Result<(), String> {
    let name = wide(path);
    let attrs = unsafe { GetFileAttributesW(name.as_ptr()) };
    if attrs != INVALID_FILE_ATTRIBUTES && attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Папка службы не должна быть ссылкой".into());
    }
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(SDDL).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(error("Не удалось подготовить права службы"));
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let created = !directory
            || attrs != INVALID_FILE_ATTRIBUTES
            || CreateDirectoryW(name.as_ptr(), &sa) != 0;
        let ok = created
            && SetFileSecurityW(
                name.as_ptr(),
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            ) != 0;
        LocalFree(descriptor);
        if !ok {
            return Err(error("Не удалось защитить файлы службы"));
        }
    }
    Ok(())
}
fn file_hash(path: &Path) -> Result<String, String> {
    let mut f = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn manifest(text: &str) -> Result<std::collections::BTreeMap<String, String>, String> {
    let map: std::collections::BTreeMap<String, String> =
        serde_json::from_str(text).map_err(|_| "В сборке нет проверенного комплекта службы")?;
    if map.len() != PAYLOAD.len()
        || !PAYLOAD.iter().all(|n| {
            map.get(*n)
                .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    {
        return Err("Неполный комплект службы защиты".into());
    }
    Ok(map)
}
fn verify(directory: &Path, hashes: &str) -> Result<(), String> {
    for (name, expected) in manifest(hashes)? {
        let path = directory.join(name);
        let attrs = unsafe { GetFileAttributesW(wide(&path).as_ptr()) };
        if attrs == INVALID_FILE_ATTRIBUTES || attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("Неверный файл компонента защиты".into());
        }
        if file_hash(&path)? != expected {
            return Err("Проверка целостности компонента защиты не пройдена".into());
        }
    }
    Ok(())
}
fn start_service() -> Result<(), String> {
    let s = open_service(SERVICE_START | SERVICE_QUERY_STATUS)?
        .ok_or("Служба защиты не установлена")?;
    if unsafe { StartServiceW(s.0, 0, null()) } == 0
        && unsafe { GetLastError() } != ERROR_SERVICE_ALREADY_RUNNING
    {
        return Err(error("Не удалось запустить службу защиты"));
    }
    Ok(())
}
pub fn install(component: &Path, hashes: &str) -> Result<(), String> {
    verify(component, hashes)?;
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = installed_directory()?;
    let executable = root.join(EXE);
    let unchanged = executable.is_file()
        && file_hash(&executable)? == file_hash(&source)?
        && verify(&root, hashes).is_ok();
    if unchanged {
        return start_service();
    }
    if service_pid()?.is_some() {
        let status = request(&Request::Status {})?;
        if status.holds_filters() {
            return Err("Сначала явно остановите защиту приложений, затем обновите службу".into());
        }
        stop_service()?;
    }
    secure_path(&root, true)?;
    // Keep verified input files locked against replacement through the copy.
    let mut locked = Vec::new();
    for name in PAYLOAD {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(component.join(name))
            .map_err(|e| e.to_string())?;
        locked.push(file);
    }
    verify(component, hashes)?;
    let own = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&source)
        .map_err(|e| e.to_string())?;
    for name in PAYLOAD {
        let dest = root.join(name);
        if dest.exists() {
            secure_path(&dest, false)?;
        }
        if dest.is_file()
            && file_hash(&dest)? == manifest(hashes)?.get(*name).cloned().unwrap_or_default()
        {
            continue;
        }
        fs::copy(component.join(name), &dest).map_err(|e| e.to_string())?;
        secure_path(&dest, false)?;
    }
    if executable.exists() {
        secure_path(&executable, false)?;
    }
    fs::copy(&source, &executable).map_err(|e| e.to_string())?;
    secure_path(&executable, false)?;
    if file_hash(&source)? != file_hash(&executable)? {
        return Err("Не удалось проверить файл службы".into());
    }
    drop((locked, own));
    verify(&root, hashes)?;
    let command = wide(format!(
        "\"{}\" --windows-guard-service",
        executable.display()
    ));
    let m = ServiceHandle(unsafe {
        OpenSCManagerW(
            null(),
            null(),
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
        )
    });
    if m.0.is_null() {
        return Err(error("Нужны права администратора для установки службы"));
    }
    let existing = open_service(SERVICE_CHANGE_CONFIG | SERVICE_START | SERVICE_QUERY_STATUS)?;
    let s = if let Some(s) = existing {
        if unsafe {
            ChangeServiceConfigW(
                s.0,
                SERVICE_NO_CHANGE,
                SERVICE_AUTO_START,
                SERVICE_NO_CHANGE,
                command.as_ptr(),
                null(),
                null_mut(),
                null(),
                null(),
                null(),
                null(),
            )
        } == 0
        {
            return Err(error("Не удалось обновить службу"));
        }
        s
    } else {
        let h = unsafe {
            CreateServiceW(
                m.0,
                wide(NAME).as_ptr(),
                wide("Secret Tunnel — application protection").as_ptr(),
                SERVICE_CHANGE_CONFIG | SERVICE_START | SERVICE_QUERY_STATUS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                command.as_ptr(),
                null(),
                null_mut(),
                wide("BFE\0Tcpip\0").as_ptr(),
                null(),
                null(),
            )
        };
        if h.is_null() {
            return Err(error("Не удалось установить службу защиты"));
        }
        ServiceHandle(h)
    };
    let mut actions = [
        SC_ACTION {
            Type: SC_ACTION_RESTART,
            Delay: 1000,
        },
        SC_ACTION {
            Type: SC_ACTION_RESTART,
            Delay: 3000,
        },
        SC_ACTION {
            Type: SC_ACTION_RESTART,
            Delay: 5000,
        },
    ];
    let failure = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: 60,
        lpRebootMsg: null_mut(),
        lpCommand: null_mut(),
        cActions: actions.len() as u32,
        lpsaActions: actions.as_mut_ptr(),
    };
    if unsafe {
        ChangeServiceConfig2W(
            s.0,
            SERVICE_CONFIG_FAILURE_ACTIONS,
            (&failure as *const SERVICE_FAILURE_ACTIONSW).cast(),
        )
    } == 0
    {
        return Err(error("Не удалось настроить восстановление службы"));
    }
    let recover_errors = SERVICE_FAILURE_ACTIONS_FLAG {
        fFailureActionsOnNonCrashFailures: 1,
    };
    if unsafe {
        ChangeServiceConfig2W(
            s.0,
            SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
            (&recover_errors as *const SERVICE_FAILURE_ACTIONS_FLAG).cast(),
        )
    } == 0
    {
        return Err(error(
            "Не удалось настроить восстановление после ошибки службы",
        ));
    }
    start_service()
}
fn stop_service() -> Result<(), String> {
    stop_service_wait(Duration::from_secs(12))
}
fn stop_service_wait(budget: Duration) -> Result<(), String> {
    let Some(s) = open_service(SERVICE_STOP | SERVICE_QUERY_STATUS)? else {
        return Ok(());
    };
    let mut status: SERVICE_STATUS = unsafe { zeroed() };
    if unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut status) } == 0
        && unsafe { GetLastError() } != ERROR_SERVICE_NOT_ACTIVE
    {
        return Err(error("Не удалось остановить службу"));
    }
    let deadline = Instant::now() + budget;
    while service_pid()?.is_some() {
        if Instant::now() >= deadline {
            return Err("Служба не подтвердила остановку".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
pub fn configured() -> bool {
    installed_directory().is_ok_and(|root| root.join("policy.json").exists())
}
/// A stopped service may still have a saved policy or an orphan worker. Do not
/// interpret an unavailable pipe or unreadable state as permission to update.
pub fn prepare_app_update() -> Result<(), String> {
    let root = installed_directory()?;
    let policy = match fs::metadata(root.join("policy.json")) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            return Err(format!(
                "Не удалось проверить защиту перед обновлением: {e}"
            ))
        }
    };
    if policy
        || !records(&root)?.is_empty()
        || probe()?.is_some_and(|s| s.holds_filters() || s.pid.is_some())
    {
        return Err("Перед обновлением явно остановите защиту приложений в Secret Tunnel. Закрытие окна не снимает защиту.".into());
    }
    Ok(())
}

/// The installer helper alone may offer UAC. A fresh per-user installation
/// with no guard needs neither elevation nor changes to system services.
pub fn installer_needs_admin() -> Result<bool, String> {
    // Access denied is an unknown installation, never a fresh install. Let the
    // elevated helper check it rather than silently proceeding without guard.
    if !matches!(open_service(SERVICE_QUERY_STATUS), Ok(None)) {
        return Ok(true);
    }
    match fs::metadata(installed_directory()?) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Ok(true),
    }
}
/// Only an explicit user release may use this recovery path. Automatic errors
/// retain filters; they never invoke this function.
pub fn release() -> Result<(), String> {
    let root = installed_directory()?;
    if root.exists() {
        secure_path(&root, true)?;
        // Persist explicit release before touching any holder. SCM recovery or
        // a crash midway through cleanup must not resurrect the saved policy.
        if !root.join("release.json").exists() {
            atomic_json(&root.join("release.json"), &true)?;
        }
    }
    if service_pid()?.is_some() && request(&Request::Stop {}).is_ok() {
        return Ok(());
    }
    // ControlService itself can wait ~30 seconds for a frozen dispatcher.
    // Failed bounded IPC plus explicit release authorizes terminating only the
    // SCM-identified, protected executable. The durable marker prevents restart.
    {
        if let Some(pid) = service_pid()? {
            let process = Handle(unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE,
                    0,
                    pid,
                )
            });
            if process.0.is_null()
                || !same_path(&process_image(process.0)?, &root.join(EXE))
                || service_pid()? != Some(pid)
            {
                return Err("Не удалось подтвердить зависшую службу для остановки".into());
            }
            if unsafe { TerminateProcess(process.0, 0) } == 0
                || unsafe { WaitForSingleObject(process.0, 5000) } != WAIT_OBJECT_0
            {
                return Err(error("Не удалось завершить зависшую службу"));
            }
        }
    }
    kill_orphans(&root)?;
    match fs::remove_file(root.join("policy.json")) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let _ = fs::remove_file(root.join("workers.json"));
    Ok(())
}
pub fn uninstall() -> Result<(), String> {
    release()?;
    stop_service()?;
    let root = installed_directory()?;
    if let Some(s) = open_service(DELETE)? {
        if unsafe { DeleteService(s.0) } == 0 {
            return Err(error("Не удалось удалить службу"));
        }
    }
    // A loaded signed driver may remain locked. Never schedule deletion on reboot.
    for name in PAYLOAD.iter().copied().chain([EXE]) {
        let _ = fs::remove_file(root.join(name));
    }
    for name in [
        "release.json",
        "release.pending",
        "policy.pending",
        "workers.pending",
        "last-error.json",
        "last-error.pending",
    ] {
        let _ = fs::remove_file(root.join(name));
    }
    let _ = fs::remove_dir(root);
    Ok(())
}

fn transfer(process: HANDLE, source: HANDLE) -> Result<usize, String> {
    unsafe {
        let mut target = null_mut();
        if DuplicateHandle(
            GetCurrentProcess(),
            source,
            process,
            &mut target,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        ) == 0
        {
            Err(error("Не удалось передать фильтр"))
        } else {
            Ok(target as usize)
        }
    }
}
type OpenDivert = unsafe extern "C" fn(*const i8, i32, i16, u64) -> HANDLE;
type CloseDivert = unsafe extern "C" fn(HANDLE) -> i32;
struct Divert {
    library: HMODULE,
    open: OpenDivert,
    close: CloseDivert,
}
unsafe impl Send for Divert {}
unsafe impl Sync for Divert {}
impl Drop for Divert {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.library);
        }
    }
}
struct Lease {
    handle: HANDLE,
    api: Arc<Divert>,
}
unsafe impl Send for Lease {}
impl Drop for Lease {
    fn drop(&mut self) {
        unsafe {
            (self.api.close)(self.handle);
        }
    }
}
impl Divert {
    fn load(root: &Path) -> Result<Arc<Self>, String> {
        unsafe {
            let library = LoadLibraryExW(
                wide(root.join("WinDivert.dll")).as_ptr(),
                null_mut(),
                0x100 | 0x800,
            );
            if library.is_null() {
                return Err(error("Не удалось загрузить WinDivert"));
            }
            let open = GetProcAddress(library, c"WinDivertOpen".as_ptr().cast());
            let close = GetProcAddress(library, c"WinDivertClose".as_ptr().cast());
            if open.is_none() || close.is_none() {
                FreeLibrary(library);
                return Err("Неполный API WinDivert".into());
            }
            Ok(Arc::new(Self {
                library,
                open: std::mem::transmute(open.unwrap()),
                close: std::mem::transmute(close.unwrap()),
            }))
        }
    }
    fn lease(self: &Arc<Self>, filter: &str, priority: i16, flags: u64) -> Result<Lease, String> {
        let filter = std::ffi::CString::new(filter.trim()).map_err(|e| e.to_string())?;
        let h = unsafe { (self.open)(filter.as_ptr(), 0, priority, flags) };
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            Err(error("Не удалось включить сетевую защиту"))
        } else {
            Ok(Lease {
                handle: h,
                api: self.clone(),
            })
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRecord {
    pid: u32,
    created: u64,
}
fn creation(handle: HANDLE) -> Result<u64, String> {
    unsafe {
        let (mut a, mut b, mut c, mut d) = (zeroed(), zeroed(), zeroed(), zeroed());
        if GetProcessTimes(handle, &mut a, &mut b, &mut c, &mut d) == 0 {
            return Err(error("Не удалось проверить процесс"));
        }
        Ok(((a.dwHighDateTime as u64) << 32) | a.dwLowDateTime as u64)
    }
}
fn process_image(handle: HANDLE) -> Result<PathBuf, String> {
    let mut buffer = vec![0u16; 32768];
    let mut len = buffer.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) } == 0 {
        return Err(error("Не удалось проверить файл процесса"));
    }
    Ok(PathBuf::from(String::from_utf16_lossy(
        &buffer[..len as usize],
    )))
}
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .eq_ignore_ascii_case(b.to_string_lossy().trim_start_matches(r"\\?\"))
}
fn records(root: &Path) -> Result<Vec<WorkerRecord>, String> {
    match fs::read(root.join("workers.json")) {
        Ok(bytes) => {
            if bytes.len() > 8192 {
                return Err("Слишком большой журнал процессов службы".into());
            }
            let records: Vec<WorkerRecord> =
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if records.len() > 8 {
                return Err("Требуется восстановление службы защиты".into());
            }
            Ok(records)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}
fn kill_record(root: &Path, record: &WorkerRecord) -> Result<(), String> {
    unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE,
            0,
            record.pid,
        );
        if h.is_null() {
            if GetLastError() == ERROR_INVALID_PARAMETER {
                return Ok(());
            }
            return Err(error("Не удалось проверить старый процесс защиты"));
        }
        let h = Handle(h);
        if WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0 {
            return Ok(());
        }
        if creation(h.0)? != record.created {
            return Ok(());
        } // Recycled PID is not our worker.
        if !same_path(&process_image(h.0)?, &root.join(CLI)) {
            return Err("Идентичность старого процесса защиты не совпала".into());
        }
        if TerminateProcess(h.0, 0) == 0 {
            return Err(error("Не удалось завершить старый процесс защиты"));
        }
        if WaitForSingleObject(h.0, 5000) != WAIT_OBJECT_0 {
            return Err("Старый процесс защиты не завершился".into());
        }
        Ok(())
    }
}
fn kill_orphans(root: &Path) -> Result<(), String> {
    for record in records(root)? {
        kill_record(root, &record)?;
    }
    Ok(())
}
fn atomic_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let temp = path.with_extension("pending");
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    {
        let mut f = File::create(&temp).map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    secure_path(&temp, false)?;
    if unsafe {
        MoveFileExW(
            wide(&temp).as_ptr(),
            wide(path).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(error("Не удалось сохранить состояние защиты"));
    }
    Ok(())
}

struct Session {
    root: PathBuf,
    hashes: String,
    capture: Option<Lease>,
    dns: Option<Lease>,
    child: Option<Child>,
    events: Option<mpsc::Receiver<String>>,
    heartbeat: crate::Heartbeat,
    worker_since: Instant,
    ping_id: u8,
    status: Arc<Mutex<Status>>,
}
impl Session {
    fn start(&mut self, profile: Value, explicit: bool) -> Result<(), String> {
        validate_policy(&profile)?;
        verify(&self.root, &self.hashes)?;
        if explicit {
            match fs::remove_file(self.root.join("release.json")) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        } else if self.root.join("release.json").exists() {
            return Err("Запрошена явная остановка защиты".into());
        }
        let current = self.status.lock().unwrap().clone();
        if current.ready && current.policy_sha256 == policy_sha256(&profile) {
            return Ok(());
        }
        atomic_json(&self.root.join("policy.json"), &profile)?;
        if self.capture.is_none() {
            let api = Divert::load(&self.root)?;
            if self.dns.is_none() {
                self.dns = Some(api.lease(DNS, -1000, 2)?);
            }
            self.capture = Some(api.lease(CAPTURE, 123, 0).inspect_err(|error| {
                // DNS still blocks port 53. Keep it through retries, but never
                // claim that application capture has been established.
                let mut status = self.status.lock().unwrap();
                status.dns_only = true;
                status.error.clone_from(error);
            })?);
        }
        {
            let mut s = self.status.lock().unwrap();
            s.active = true;
            s.dns_only = false;
            s.ready = false;
            s.worker_started_at_ms = None;
            s.worker_ready_at_ms = None;
            s.error.clear();
        }
        self.spawn(&profile)
    }
    fn spawn(&mut self, profile: &Value) -> Result<(), String> {
        let mut previous = records(&self.root)?;
        previous.retain(|record| unsafe {
            let h = Handle(OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
                0,
                record.pid,
            ));
            if h.0.is_null() {
                return GetLastError() != ERROR_INVALID_PARAMETER;
            }
            WaitForSingleObject(h.0, 0) != WAIT_OBJECT_0
                && creation(h.0).is_ok_and(|t| t == record.created)
        });
        if previous.len() >= 8 {
            return Err("Слишком много незавершённых процессов защиты".into());
        }
        let mut child = Command::new(self.root.join(CLI))
            .args([
                "--profile",
                "policy.json",
                "--verbose",
                "1",
                "--capture-stdin",
                "--strict-guard",
            ])
            .current_dir(&self.root)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let started_at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis() as u64;
        let record = WorkerRecord {
            pid: child.id(),
            created: creation(child.as_raw_handle())?,
        };
        previous.push(record.clone());
        if let Err(e) = atomic_json(&self.root.join("workers.json"), &previous) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        let (send, events) = mpsc::channel();
        let stdout = child.stdout.take().ok_or("Нет канала рабочего процесса")?;
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if matches!(line.as_str(), "ST_GUARD_LEASED" | "ST_GUARD_RUNNING")
                    || line.starts_with("ST_GUARD_PONG:")
                {
                    let _ = send.send(line);
                }
            }
        });
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(
                move || {
                    for _ in BufReader::new(stderr).lines().map_while(Result::ok) {}
                },
            );
        }
        let attempt = (|| {
            let capture = transfer(
                child.as_raw_handle(),
                self.capture.as_ref().ok_or("Нет capture lease")?.handle,
            )?;
            let dns = transfer(
                child.as_raw_handle(),
                self.dns.as_ref().ok_or("Нет DNS lease")?.handle,
            )?;
            let input = child
                .stdin
                .as_mut()
                .ok_or("Нет канала управления рабочим процессом")?;
            writeln!(input, "{capture}\n{dns}")
                .and_then(|_| input.flush())
                .map_err(|e| e.to_string())?;
            if events
                .recv_timeout(Duration::from_secs(6))
                .map_err(|_| "Рабочий процесс не подтвердил фильтры")?
                != "ST_GUARD_LEASED"
            {
                return Err("Неверное подтверждение фильтров".into());
            }
            // At least the new child now owns both leases before any old owner
            // is terminated. A supervisor crash at this point remains closed.
            for old in previous.iter().filter(|r| r.pid != record.pid) {
                kill_record(&self.root, old)?;
            }
            if let Some(mut old) = self.child.take() {
                let _ = old.wait();
            }
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"a")
                .map_err(|e| e.to_string())?;
            if events
                .recv_timeout(Duration::from_secs(6))
                .map_err(|_| "Перехватчик не подтвердил запуск")?
                != "ST_GUARD_RUNNING"
            {
                return Err("Неверное подтверждение запуска".into());
            }
            let healthy_by = Instant::now() + Duration::from_secs(3);
            loop {
                child
                    .stdin
                    .as_mut()
                    .unwrap()
                    .write_all(&[b'p', 0])
                    .map_err(|e| e.to_string())?;
                match events.recv_timeout(Duration::from_millis(200)) {
                    Ok(line) if line == "ST_GUARD_PONG:0" => break,
                    _ if Instant::now() < healthy_by => {}
                    _ => return Err("Обработчики перехвата не подтвердили готовность".into()),
                }
            }
            atomic_json(&self.root.join("workers.json"), &vec![record.clone()])?;
            Ok::<(), String>(())
        })();
        if let Err(e) = attempt {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        let mut s = self.status.lock().unwrap();
        s.active = true;
        s.ready = true;
        s.pid = Some(child.id());
        s.worker_started_at_ms = Some(started_at_ms);
        // This is after RUNNING and the first health PONG, not process creation.
        s.worker_ready_at_ms = Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis() as u64);
        s.policy_sha256 = policy_sha256(profile);
        s.error.clear();
        drop(s);
        self.child = Some(child);
        self.events = Some(events);
        self.heartbeat = crate::Heartbeat::default();
        self.worker_since = Instant::now();
        self.ping_id = 0;
        Ok(())
    }
    fn check_worker(&mut self) -> Result<(), String> {
        let child = self.child.as_mut().ok_or("Нет процесса перехватчика")?;
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("Перехватчик завершился; трафик удерживается".into());
        }
        let reply = self.events.as_ref().is_some_and(|events| {
            events
                .try_iter()
                .any(|line| line == format!("ST_GUARD_PONG:{}", self.ping_id))
        });
        let ping = self
            .heartbeat
            .poll(self.worker_since.elapsed(), reply)
            .map_err(|_| "Перехватчик не отвечает; трафик удерживается".to_string())?;
        if ping {
            self.ping_id = self.ping_id.wrapping_add(1);
            child
                .stdin
                .as_mut()
                .ok_or("Нет канала перехватчика")?
                .write_all(&[b'p', self.ping_id])
                .map_err(|_| "Канал перехватчика закрыт; трафик удерживается".to_string())?;
        }
        Ok(())
    }
    fn stop(&mut self, forget: bool) -> Result<(), String> {
        // Explicit release is the only normal path that closes both leases.
        if forget && !self.root.join("release.json").exists() {
            atomic_json(&self.root.join("release.json"), &true)?;
        }
        if forget || self.root.join("release.json").exists() {
            match fs::remove_file(self.root.join("policy.json")) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        kill_orphans(&self.root)?;
        if let Some(mut child) = self.child.take() {
            let _ = child.wait();
        }
        self.capture.take();
        self.dns.take();
        self.events.take();
        let _ = fs::remove_file(self.root.join("workers.json"));
        *self.status.lock().unwrap() = Status {
            protocol: PROTOCOL,
            ..Default::default()
        };
        Ok(())
    }
}

fn overlapped_io(
    handle: HANDLE,
    buffer: *mut u8,
    len: usize,
    write: bool,
    deadline: Instant,
) -> Result<usize, String> {
    unsafe {
        let event = Handle(CreateEventW(null(), 1, 0, null()));
        if event.0.is_null() {
            return Err(error("Не удалось создать событие IPC"));
        }
        let mut op: OVERLAPPED = zeroed();
        op.hEvent = event.0;
        let mut count = 0;
        let ok = if write {
            WriteFile(handle, buffer, len as u32, &mut count, &mut op)
        } else {
            ReadFile(handle, buffer, len as u32, &mut count, &mut op)
        };
        if ok == 0 {
            if GetLastError() != ERROR_IO_PENDING {
                return Err(error("Ошибка канала службы"));
            }
            let ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(u32::MAX as u128) as u32;
            if WaitForSingleObject(event.0, ms) != WAIT_OBJECT_0 {
                CancelIoEx(handle, &op);
                GetOverlappedResult(handle, &op, &mut count, 1);
                return Err("Истёк срок ответа службы защиты".into());
            }
            if GetOverlappedResult(handle, &op, &mut count, 1) == 0 {
                return Err(error("Ошибка ответа службы"));
            }
        }
        Ok(count as usize)
    }
}
fn read_exact(handle: HANDLE, buf: &mut [u8], deadline: Instant) -> Result<(), String> {
    let mut pos = 0;
    while pos < buf.len() {
        let n = overlapped_io(
            handle,
            buf[pos..].as_mut_ptr(),
            buf.len() - pos,
            false,
            deadline,
        )?;
        if n == 0 {
            return Err("Канал службы закрыт".into());
        }
        pos += n;
    }
    Ok(())
}
fn read_frame(handle: HANDLE, timeout: Duration) -> Result<Vec<u8>, String> {
    let deadline = Instant::now() + timeout;
    let mut len = [0u8; 4];
    read_exact(handle, &mut len, deadline)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_MESSAGE {
        return Err("Неверный размер сообщения службы".into());
    }
    let mut buf = vec![0; len];
    read_exact(handle, &mut buf, deadline)?;
    Ok(buf)
}
fn write_frame(handle: HANDLE, value: &impl Serialize) -> Result<(), String> {
    let body = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if body.len() > MAX_MESSAGE {
        return Err("Слишком большой ответ службы".into());
    }
    let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
    bytes.extend(body);
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut pos = 0;
    while pos < bytes.len() {
        let n = overlapped_io(
            handle,
            bytes[pos..].as_mut_ptr(),
            bytes.len() - pos,
            true,
            deadline,
        )?;
        if n == 0 {
            return Err("Канал службы закрыт".into());
        }
        pos += n;
    }
    Ok(())
}
pub fn probe() -> Result<Option<Status>, String> {
    if service_pid()?.is_none() {
        if installed_directory()?.join("policy.json").exists() {
            return Err(
                "Служба защиты восстанавливается; состояние фильтров пока не подтверждено".into(),
            );
        }
        return Ok(None);
    }
    request(&Request::Status {}).map(Some)
}
pub fn request(request: &Request) -> Result<Status, String> {
    let name = pipe_name();
    let timeout = match request {
        Request::Status {} => 1,
        Request::Stop {} => 6,
        _ => 16,
    };
    let deadline = Instant::now()
        + Duration::from_secs(if matches!(request, Request::Status {}) {
            1
        } else {
            4
        });
    let pid = loop {
        if let Some(pid) = service_pid()? {
            if unsafe { WaitNamedPipeW(name.as_ptr(), 200) } != 0 {
                break pid;
            }
        }
        if Instant::now() >= deadline {
            return Err(error("Служба защиты не отвечает"));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let h = Handle(unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            null_mut(),
        )
    });
    if h.0 == INVALID_HANDLE_VALUE {
        return Err(error("Нет доступа к службе защиты"));
    }
    let mut server = 0;
    if unsafe { GetNamedPipeServerProcessId(h.0, &mut server) } == 0 || server != pid {
        return Err("Не совпала идентичность службы защиты".into());
    }
    let process = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, server) });
    if process.0.is_null()
        || !same_path(
            &process_image(process.0)?,
            &installed_directory()?.join(EXE),
        )
    {
        return Err("Неверный файл службы защиты".into());
    }
    write_frame(h.0, request)?;
    let result: Response = serde_json::from_slice(&read_frame(h.0, Duration::from_secs(timeout))?)
        .map_err(|e| e.to_string())?;
    let mut ack = [1u8];
    let _ = overlapped_io(
        h.0,
        ack.as_mut_ptr(),
        1,
        true,
        Instant::now() + Duration::from_secs(1),
    );
    if result.status.protocol != PROTOCOL {
        return Err("Обновите службу защиты: другая версия протокола".into());
    }
    if let Some(error) = result.error {
        return Err(error);
    }
    Ok(result.status)
}

enum Control {
    Start(Value, mpsc::SyncSender<Result<(), String>>),
    Stop(mpsc::SyncSender<Result<(), String>>),
}
fn respond(handle: HANDLE, response: &Response) -> Result<(), String> {
    write_frame(handle, response)?;
    let mut ack = [0u8];
    let _ = read_exact(handle, &mut ack, Instant::now() + Duration::from_secs(2));
    Ok(())
}
fn serve(status: Arc<Mutex<Status>>, control: mpsc::Sender<Control>) -> Result<(), String> {
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide("D:P(A;;GA;;;SY)(A;;GA;;;BA)").as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(error("Не удалось защитить канал"));
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        while WaitForSingleObject(STOP.load(Ordering::SeqCst), 0) != WAIT_OBJECT_0 {
            let h = Handle(CreateNamedPipeW(
                pipe_name().as_ptr(),
                PIPE_ACCESS_DUPLEX_ | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX_MESSAGE as u32,
                MAX_MESSAGE as u32,
                0,
                &sa,
            ));
            if h.0 == INVALID_HANDLE_VALUE {
                LocalFree(descriptor);
                return Err(error("Не удалось открыть защищённый канал службы"));
            }
            let event = Handle(CreateEventW(null(), 1, 0, null()));
            let mut op: OVERLAPPED = zeroed();
            op.hEvent = event.0;
            let connected = ConnectNamedPipe(h.0, &mut op) != 0;
            if !connected && GetLastError() != ERROR_PIPE_CONNECTED {
                if GetLastError() != ERROR_IO_PENDING {
                    continue;
                }
                let events = [STOP.load(Ordering::SeqCst), event.0];
                let wait = WaitForMultipleObjects(2, events.as_ptr(), 0, INFINITE);
                if wait != WAIT_OBJECT_0 + 1 {
                    CancelIoEx(h.0, &op);
                    let mut n = 0;
                    GetOverlappedResult(h.0, &op, &mut n, 1);
                    break;
                }
                let mut n = 0;
                if GetOverlappedResult(h.0, &op, &mut n, 1) == 0 {
                    continue;
                }
            }
            let action = (|| {
                let request: Request =
                    serde_json::from_slice(&read_frame(h.0, Duration::from_secs(2))?)
                        .map_err(|e| e.to_string())?;
                let result = match request {
                    Request::Status {} => Ok(()),
                    Request::Start { profile } => {
                        validate_policy(&profile)?;
                        let (s, r) = mpsc::sync_channel(1);
                        control
                            .send(Control::Start(profile, s))
                            .map_err(|e| e.to_string())?;
                        r.recv_timeout(Duration::from_secs(14)).map_err(|_| {
                            "Служба применяет защиту; проверьте состояние".to_string()
                        })?
                    }
                    Request::Stop {} => {
                        let (s, r) = mpsc::sync_channel(1);
                        control.send(Control::Stop(s)).map_err(|e| e.to_string())?;
                        r.recv_timeout(Duration::from_secs(14))
                            .map_err(|_| "Служба ещё останавливает защиту".to_string())?
                    }
                };
                respond(
                    h.0,
                    &Response {
                        status: status.lock().unwrap().clone(),
                        error: result.err(),
                    },
                )
            })();
            if let Err(error) = action {
                let _ = respond(
                    h.0,
                    &Response {
                        status: status.lock().unwrap().clone(),
                        error: Some(error),
                    },
                );
            }
            DisconnectNamedPipe(h.0);
        }
        LocalFree(descriptor);
        Ok(())
    }
}
fn report(state: u32, code: u32) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: code,
        dwServiceSpecificExitCode: if code == ERROR_SERVICE_SPECIFIC_ERROR {
            1
        } else {
            0
        },
        dwCheckPoint: 0,
        dwWaitHint: 10000,
    };
    unsafe {
        SetServiceStatus(SCM.load(Ordering::SeqCst), &status);
    }
}
unsafe extern "system" fn handler(code: u32, _: u32, _: *mut c_void, _: *mut c_void) -> u32 {
    #[cfg(feature = "qa")]
    if code == 128 {
        FAIL.store(true, Ordering::SeqCst);
    }
    if code == SERVICE_CONTROL_STOP || code == SERVICE_CONTROL_SHUTDOWN {
        report(SERVICE_STOP_PENDING, 0);
        SetEvent(STOP.load(Ordering::SeqCst));
    }
    0
}
unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    let h = RegisterServiceCtrlHandlerExW(wide(NAME).as_ptr(), Some(handler), null());
    if h.is_null() {
        return;
    }
    SCM.store(h, Ordering::SeqCst);
    let stop = Handle(CreateEventW(null(), 1, 0, null()));
    STOP.store(stop.0, Ordering::SeqCst);
    report(SERVICE_START_PENDING, 0);
    let result = (|| {
        let root = installed_directory()?;
        let hashes = OPTIONS.get().ok_or("Нет manifest службы")?.clone();
        verify(&root, &hashes)?;
        let status = Arc::new(Mutex::new(Status {
            protocol: PROTOCOL,
            ..Default::default()
        }));
        let (tx, rx) = mpsc::channel();
        let ps = status.clone();
        let server = std::thread::spawn(move || serve(ps, tx));
        let mut session = Session {
            root: root.clone(),
            hashes,
            capture: None,
            dns: None,
            child: None,
            events: None,
            heartbeat: crate::Heartbeat::default(),
            worker_since: Instant::now(),
            ping_id: 0,
            status: status.clone(),
        };
        let mut desired: Option<Value> = if root.join("release.json").exists() {
            session.stop(true)?;
            None
        } else {
            match fs::read(root.join("policy.json")) {
                Ok(bytes) if bytes.len() <= MAX_MESSAGE => {
                    Some(serde_json::from_slice(&bytes).map_err(|e| e.to_string())?)
                }
                Ok(_) => return Err("Профиль защиты слишком большой".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.to_string()),
            }
        };
        report(SERVICE_RUNNING, 0);
        let mut retry = Instant::now();
        while WaitForSingleObject(stop.0, 100) != WAIT_OBJECT_0 {
            #[cfg(feature = "qa")]
            if FAIL.load(Ordering::SeqCst) {
                return Err("QA: controlled service failure".into());
            }
            if (desired.is_some() || session.dns.is_some() || session.capture.is_some() || session.child.is_some())
                && Instant::now() >= retry
                && root.join("release.json").exists()
            {
                match session.stop(true) {
                    Ok(()) => desired = None,
                    Err(error) => status.lock().unwrap().error = error,
                }
                retry = Instant::now() + Duration::from_secs(2);
            }
            match rx.try_recv() {
                Ok(Control::Start(profile, reply)) => {
                    let result = session.start(profile.clone(), true);
                    if result.is_ok() || session.capture.is_some() || session.dns.is_some() {
                        desired = Some(profile)
                    }
                    if let Err(e) = &result {
                        status.lock().unwrap().error = e.clone();
                    }
                    retry = Instant::now() + Duration::from_secs(2);
                    let _ = reply.send(result);
                }
                Ok(Control::Stop(reply)) => {
                    let result = session.stop(true);
                    if result.is_ok() {
                        desired = None;
                    }
                    let _ = reply.send(result);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("Канал службы завершился".into())
                }
                _ => {}
            }
            if status.lock().unwrap().ready {
                if let Err(error) = session.check_worker() {
                    let mut s = status.lock().unwrap();
                    s.ready = false;
                    s.pid = None;
                    s.worker_ready_at_ms = None;
                    s.restarts += 1;
                    s.error = error;
                    retry = Instant::now();
                }
            }
            if desired.is_some() && !status.lock().unwrap().ready && Instant::now() >= retry {
                let result = session.start(desired.clone().unwrap(), false);
                if let Err(e) = result {
                    status.lock().unwrap().error = e;
                }
                retry = Instant::now() + Duration::from_secs(2);
            }
        }
        session.stop(false)?;
        let _ = server.join();
        Ok::<(), String>(())
    })();
    if let Err(error) = &result {
        if let Ok(root) = installed_directory() {
            let _ = atomic_json(&root.join("last-error.json"), error);
        }
    }
    report(
        SERVICE_STOPPED,
        if result.is_ok() {
            0
        } else {
            ERROR_SERVICE_SPECIFIC_ERROR
        },
    );
    STOP.store(null_mut(), Ordering::SeqCst);
}
pub fn run_service(hashes: &str) -> Result<(), String> {
    OPTIONS
        .set(hashes.to_string())
        .map_err(|_| "Служба уже запущена")?;
    let mut name = wide(NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: null_mut(),
            lpServiceProc: None,
        },
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(error("Не удалось запустить диспетчер службы"));
    }
    Ok(())
}
