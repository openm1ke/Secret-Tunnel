//! C API for the iOS app and its Packet Tunnel extension.
//!
//! The extension starts the shared Rust SSH core as a loopback SOCKS5 server and
//! hev-socks5-tunnel forwards utun packets into it, the same chain the Android
//! VpnService uses. Sockets opened by a Packet Tunnel provider are not routed
//! through its own tunnel, so no socket protection callback is needed here.
//!
//! Every function returning `*mut c_char` hands ownership to the caller, which
//! must release it with `st_ios_free`.

use secret_tunnel_core::embedded_ssh::{
    self, EmbeddedJump, EmbeddedOptions, EmbeddedProxy, EmbeddedServer, EmbeddedTunnelHandle,
    FlowWindow,
};
use serde::Deserialize;
use serde_json::json;
use std::ffi::{c_char, CStr, CString};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex, OnceLock,
};

use secret_tunnel_core::session_api::{self, Config, JumpConfig};

#[derive(Deserialize)]
struct ProbeConfig {
    host: String,
    port: u16,
    #[serde(default)]
    ssh_jumps: Vec<JumpConfig>,
}

fn ssh_jumps(jumps:Vec<JumpConfig>)->Result<Vec<EmbeddedJump>,String> {
    session_api::jumps(jumps).map_err(|error|error.message)
}

fn server(cfg_name: String, host: String, port: u16, user: String, key_path: String) -> EmbeddedServer {
    EmbeddedServer {
        name: cfg_name,
        host,
        port,
        user,
        key_path,
        strict_host_key_checking: "yes".into(),
    }
}

#[derive(Default)]
struct State {
    tunnel: Option<EmbeddedTunnelHandle>,
    starting: bool,
    error: String,
    totals: (u64, u64),
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static LOGS: OnceLock<Arc<Mutex<Vec<String>>>> = OnceLock::new();
static OBSERVED: OnceLock<Arc<Mutex<Option<String>>>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(Default::default)
}
fn logs() -> Arc<Mutex<Vec<String>>> {
    LOGS.get_or_init(Default::default).clone()
}
fn observed() -> Arc<Mutex<Option<String>>> {
    OBSERVED.get_or_init(Default::default).clone()
}

fn input(ptr: *const c_char) -> Result<String, String> {
    if ptr.is_null() {
        return Err("Пустая конфигурация".into());
    }
    // SAFETY: the caller passes a valid NUL-terminated string that outlives this call.
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map(str::to_owned)
        .map_err(|e| e.to_string())
}

#[no_mangle]
pub extern "C" fn st_ios_hosting(request: *const c_char, cache_dir: *const c_char, vpn_active: i32) -> *mut c_char {
    guarded(|| match (input(request), input(cache_dir)) {
        (Ok(raw), Ok(dir)) => secret_tunnel_core::hosting_catalog::request(&raw, std::path::Path::new(&dir), vpn_active != 0),
        _ => json!({"error":"Некорректный запрос каталога"}).to_string(),
    })
}

fn output(value: String) -> *mut c_char {
    CString::new(value.replace('\0', " "))
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

fn guarded(f: impl FnOnce() -> String) -> *mut c_char {
    let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| json!({"error": "Внутренняя ошибка Rust"}).to_string());
    output(value)
}

fn start(raw: String) -> Result<(), String> {
    let cfg=Config::parse(&raw,"iOS").map_err(|error|error.message)?;
    start_config(cfg).map_err(|error|error.message)
}
fn start_config(mut cfg:Config)->Result<(),session_api::ApiError> {
    cfg.validate(true)?;
    if cfg.name.is_empty(){cfg.name="iOS".into();}
    if cfg.host.trim().is_empty() || cfg.user.trim().is_empty() || cfg.port == 0 || cfg.socks_port == 0 {
        return Err("Укажите сервер, пользователя и порты 1–65535".into());
    }
    if cfg.host_key_sha256.is_empty() {
        return Err("Сначала подтвердите отпечаток ключа сервера".into());
    }
    let jumps = session_api::jumps(cfg.ssh_jumps)?;
    {
        let mut s = state().lock().map_err(|e| e.to_string())?;
        if s.starting || s.tunnel.is_some() {
            return Err(session_api::ErrorCode::Busy.into());
        }
        s.starting = true;
        s.error.clear();
        if cfg.new_session {
            s.totals = (0, 0);
        }
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    session_api::source().begin(generation,cfg.new_session,cfg.dns.clone());
    if cfg.new_session {
        if let Ok(mut l) = logs().lock() {
            l.clear();
        }
    }
    if let Ok(mut o) = observed().lock() {
        *o = None;
    }
    // Network Extension memory is tight on iOS: keep UDP buffers and session caps modest.
    // Listen on IPv6 loopback: hev-socks5-tunnel always uses AF_INET6 sockets, and inside
    // the extension (with ::/0 routed into utun) a v4-mapped ::ffff:127.0.0.1 connect fails.
    let result = embedded_ssh::start_typed_cancellable(
        server(cfg.name, cfg.host, cfg.port, cfg.user, cfg.key_path),
        EmbeddedProxy {
            host: "::1".into(),
            port: cfg.socks_port,
        },
        logs(),
        EmbeddedOptions {
            security_observer: None,
            on_exit:Some(Arc::new(move||session_api::source().failed(generation,session_api::ErrorCode::OperationFailed))),
            dns: cfg.dns,
            host_key_sha256: Some(cfg.host_key_sha256),
            observed_host_key: Some(observed()),
            protect_socket: None,
            jumps,
            // The extension's memory limit is tens of MB: keep the 2 MiB SSH
            // window here even though desktop and Android default to 4 MiB.
            ssh_tuning: embedded_ssh::SshTuning {
                channel_receive_window_bytes: cfg
                    .ssh_tuning
                    .channel_receive_window_bytes
                    .min(2 * 1024 * 1024),
                // A stalled consumer may hold one window per flow inside the
                // extension's ~50 MB memory limit.
                tcp_receive_window_bytes: cfg.ssh_tuning.tcp_receive_window_bytes.min(256 * 1024),
                ..cfg.ssh_tuning
            },
            probe_ipv6: true,
            // Extension memory is tight, so UDP uses the TCP window size. Agents built
            // before the receive budget was sized for the largest window still reserve
            // 128 KiB per UDP flow out of `limit × 64 KiB`; see max_connections below.
            udp_receive_window: Some(FlowWindow {
                bytes: 64 * 1024,
                slots: 64,
            }),
            cap_default_udp_receive_slots: true,
            agent_udp_receive_window: None,
                bind_physical_interface: false,
                route_note: None,
            // The receive budget is accounting, not preallocated memory. With an agent
            // older than the budget fix, half of this limit is usable for UDP flows, so
            // a small cap made it reject new flows during page loads on the device.
            max_connections: if cfg.max_connections == 0 {
                1024
            } else {
                cfg.max_connections.clamp(32, 1024)
            },
            ..Default::default()
        },
        &|| GENERATION.load(Ordering::SeqCst) != generation,
    );
    let mut s = state().lock().map_err(|e| e.to_string())?;
    s.starting = false;
    if GENERATION.load(Ordering::SeqCst)!=generation {session_api::source().finish_stop(GENERATION.load(Ordering::SeqCst));}
    match result {
        Ok(tunnel) if GENERATION.load(Ordering::SeqCst) == generation => {
            session_api::source().connected(generation,tunnel.dns_policy());
            s.tunnel = Some(tunnel);
            Ok(())
        }
        Ok(tunnel) => {
            drop(s);
            tunnel.stop();
            Err(session_api::ErrorCode::Cancelled.into())
        }
        Err(error) => {
            session_api::source().failed(generation,error.code);
            s.error = error.message.clone();
            secret_tunnel_core::log_line(&logs(), format!("SSH: {error}"));
            Err(error)
        }
    }
}

/// Starts SSH and the loopback SOCKS5 server. Returns "" on success or an error message.
#[no_mangle]
pub extern "C" fn st_ios_start(config_json: *const c_char) -> *mut c_char {
    let raw = input(config_json);
    let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| raw.and_then(start)))
        .unwrap_or_else(|_| Err("Внутренняя ошибка Rust SSH".into()));
    output(value.err().unwrap_or_default())
}

/// Stops the tunnel (or cancels a start in progress).
fn stop_native() {
    let generation=GENERATION.fetch_add(1, Ordering::SeqCst)+1;
    session_api::source().stopping(generation);
    let tunnel = {
        let mut s=state().lock().unwrap_or_else(|e|e.into_inner());
        let t = s.tunnel.take();
        if let Some(t) = &t {
            let (rx, tx) = t.traffic_totals();
            s.totals.0 = s.totals.0.saturating_add(rx);
            s.totals.1 = s.totals.1.saturating_add(tx);
        }
        t
    };
    if let Some(tunnel) = tunnel {
        tunnel.stop();
    }
    if !state().lock().unwrap_or_else(|e|e.into_inner()).starting {session_api::source().finish_stop(generation);}

}
#[no_mangle]
pub extern "C" fn st_ios_stop(){stop_native();}

/// JSON status: running, error, rx/tx byte totals, recent log lines.
fn status_value()->serde_json::Value {
        let Ok(mut s) = state().lock() else {
            return json!({"error": "state lock"});
        };
        if let Some(error) = s.tunnel.as_ref().and_then(|t| t.try_wait_typed()) {
            session_api::source().failed(GENERATION.load(Ordering::SeqCst),error.code);
            s.error = error.message;
        }
        let current = s.tunnel.as_ref().map(|t| t.traffic_totals()).unwrap_or_default();
        let logs = logs().lock().map(|l| l.clone()).unwrap_or_default();
        let tail: Vec<String> = logs.iter().rev().take(80).rev().cloned().collect();
        session_api::source().totals(GENERATION.load(Ordering::SeqCst),s.totals.0.saturating_add(current.0),s.totals.1.saturating_add(current.1));
        json!({
            "running": s.tunnel.is_some() && s.error.is_empty(),
            "starting": s.starting,
            "error": s.error,
            "rx": s.totals.0.saturating_add(current.0),
            "tx": s.totals.1.saturating_add(current.1),
            "agent": s.tunnel.as_ref().map(|t| t.agent_summary()),
            "health": s.tunnel.as_ref().filter(|_| s.error.is_empty()).map(|t| t.transport_health()),
            "ipv6": s.tunnel.as_ref().and_then(|t| t.ipv6_status()),
            "observed_host_key": observed().lock().map(|o| o.clone()).unwrap_or_default(),
            "logs": tail,
        })
}
#[no_mangle]
pub extern "C" fn st_ios_status()->*mut c_char {guarded(||status_value().to_string())}

/// Fetches the server host key fingerprint: {"fingerprint": "..."} or {"error": "..."}.
#[no_mangle]
pub extern "C" fn st_ios_probe(config_json: *const c_char) -> *mut c_char {
    let raw = input(config_json);
    guarded(|| {
        let result = (|| -> Result<String, String> {
            let cfg: ProbeConfig = serde_json::from_str(&raw?).map_err(|e| e.to_string())?;
            if cfg.host.trim().is_empty() || cfg.port == 0 {
                return Err("Укажите адрес и порт сервера".into());
            }
            embedded_ssh::probe_server(&cfg.host, cfg.port, ssh_jumps(cfg.ssh_jumps)?)
        })();
        match result {
            Ok(pin) => json!({"fingerprint": pin}).to_string(),
            Err(e) => json!({"error": embedded_ssh::setup::friendly_error(&e)}).to_string(),
        }
    })
}

/// Logs in with the key and checks the server agent: {"ok": bool, "summary"|"error": "..."}.
#[no_mangle]
pub extern "C" fn st_ios_check(config_json: *const c_char) -> *mut c_char {
    let raw = input(config_json);
    guarded(|| {
        let result = (|| -> Result<String, String> {
            let cfg: Config = serde_json::from_str(&raw?).map_err(|e| e.to_string())?;
            if cfg.host.trim().is_empty() || cfg.user.trim().is_empty() || cfg.port == 0 || cfg.host_key_sha256.is_empty() {
                return Err("Укажите сервер, ключ и подтверждённый отпечаток".into());
            }
            embedded_ssh::diagnose_server_with_options(
                server(cfg.name, cfg.host, cfg.port, cfg.user, cfg.key_path),
                EmbeddedOptions {
                    host_key_sha256: Some(cfg.host_key_sha256),
                    jumps: ssh_jumps(cfg.ssh_jumps)?,
                    ssh_tuning: cfg.ssh_tuning,
                    dns: cfg.dns,
                    ..Default::default()
                },
                cfg.check_agent.unwrap_or(true),
            )
        })();
        match result {
            Ok(summary) => json!({"ok": true, "summary": summary}).to_string(),
            Err(error) => json!({"ok": false, "error": embedded_ssh::setup::friendly_error(&error)}).to_string(),
        }
    })
}

/// Generates a separate device key without persisting it.
#[no_mangle]
pub extern "C" fn st_ios_transfer_export(document_json: *const c_char) -> *mut c_char {
    let raw = input(document_json);
    guarded(|| match raw.and_then(|raw| secret_tunnel_core::profile_exchange::export(&raw)) {
        Ok(value) => value,
        Err(error) => json!({"error":error}).to_string(),
    })
}

#[no_mangle]
pub extern "C" fn st_ios_transfer_unlock(payload: *const c_char, code: *const c_char, preview: i32) -> *mut c_char {
    let payload = input(payload); let code = input(code);
    guarded(|| match payload.and_then(|payload| code.and_then(|code| secret_tunnel_core::profile_exchange::open(&payload, &code, preview != 0))) {
        Ok(value) => value,
        Err(error) => json!({"error":error}).to_string(),
    })
}

/// Generates a separate device key without persisting it.
#[no_mangle]
pub extern "C" fn st_ios_generate_key() -> *mut c_char {
    guarded(|| match embedded_ssh::setup::generate_key() {
        Ok(key) => json!({"private": key}).to_string(),
        Err(error) => json!({"error": error}).to_string(),
    })
}

#[no_mangle]
pub extern "C" fn st_ios_enroll_password(config_json: *const c_char, password: *const c_char) -> *mut c_char {
    let raw = input(config_json);
    let password = input(password);
    guarded(|| {
        let result = (|| -> Result<(), String> {
            let cfg: Config = serde_json::from_str(&raw?).map_err(|e| e.to_string())?;
            if cfg.host.trim().is_empty() || cfg.user.trim().is_empty() || cfg.port == 0 || !cfg.ssh_jumps.is_empty() {
                return Err("Укажите адрес, SSH-порт и пользователя для прямого подключения".into());
            }
            embedded_ssh::setup::enroll_password(
                server(cfg.name, cfg.host, cfg.port, cfg.user, cfg.key_path),
                cfg.host_key_sha256, password?, false,
            )
        })();
        match result {
            Ok(()) => json!({"ok": true}).to_string(),
            Err(error) => json!({"error": embedded_ssh::setup::friendly_error(&error)}).to_string(),
        }
    })
}

#[no_mangle]
pub extern "C" fn st_ios_verify_release(sums: *const c_char, signature: *const c_char, version: *const c_char) -> *mut c_char {
    let sums = input(sums); let signature = input(signature); let version = input(version);
    guarded(|| match (sums, signature, version) {
        (Ok(sums), Ok(signature), Ok(version)) => secret_tunnel_core::release_trust::verification_json(&sums, &signature, &version),
        _ => json!({"error":"Некорректные данные подписи обновления."}).to_string(),
    })
}

#[no_mangle]
pub extern "C" fn st_ios_install_agent(config_json: *const c_char, version: *const c_char, archive_path: *const c_char) -> *mut c_char {
    let raw = input(config_json);
    let version = input(version);
    let archive = input(archive_path);
    guarded(|| {
        let result = (|| -> Result<(), String> {
            use secret_tunnel_core::agent_update;
            let cfg: Config = serde_json::from_str(&raw?).map_err(|e| e.to_string())?;
            let version = version?;
            if !agent_update::valid_version(&version) || cfg.host_key_sha256.is_empty() {
                return Err("Укажите версию агента и подтверждённый отпечаток сервера".into());
            }
            let bytes = secret_tunnel_core::release_trust::read_verified_agent(std::path::Path::new(&archive?), &version)?;
            let (status, stdout, _) = embedded_ssh::run_on_server_blocking(
                server(cfg.name, cfg.host, cfg.port, cfg.user, cfg.key_path),
                EmbeddedOptions { host_key_sha256: Some(cfg.host_key_sha256), jumps: ssh_jumps(cfg.ssh_jumps)?, ..Default::default() },
                &agent_update::agent_install_command(&version), bytes, std::time::Duration::from_secs(90),
            )?;
            if status != 0 || agent_update::agent_version_from_output(&stdout)? != Some(version.as_str()) {
                return Err("Не удалось установить агент. Требуется Linux x86_64 и доступ на запись в домашнюю папку.".into());
            }
            Ok(())
        })();
        match result {
            Ok(()) => json!({"ok": true}).to_string(),
            Err(error) => json!({"error": embedded_ssh::setup::friendly_error(&error)}).to_string(),
        }
    })
}

/// Releases a string returned by this library.
#[no_mangle]
pub extern "C" fn st_ios_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: ptr was produced by CString::into_raw in this library.
        drop(unsafe { CString::from_raw(ptr) });
    }
}

#[no_mangle]
pub extern "C" fn st_ios_key_state(path:*const c_char)->*mut c_char {
    guarded(|| match input(path).and_then(|path|embedded_ssh::identity::inspect(std::path::Path::new(&path))) {
        Ok(state)=>serde_json::to_string(&state).unwrap(),Err(error)=>json!({"error":error}).to_string()
    })
}
#[no_mangle]
pub extern "C" fn st_ios_key_unlock(path:*const c_char,phrase:*const c_char)->*mut c_char {
    guarded(|| {
        let result=(|| {
            let path=input(path)?;let phrase=zeroize::Zeroizing::new(input(phrase)?);
            embedded_ssh::identity::unlock(std::path::Path::new(&path),&phrase)
        })();
        match result {Ok(state)=>serde_json::to_string(&state).unwrap(),Err(error)=>json!({"error":error}).to_string()}
    })
}
#[no_mangle]
pub extern "C" fn st_ios_key_forget(fingerprint:*const c_char)->*mut c_char {
    guarded(|| match input(fingerprint).and_then(|fingerprint|embedded_ssh::identity::forget(&fingerprint)) {
        Ok(())=>"{}".into(),Err(error)=>json!({"error":error}).to_string()
    })
}

#[no_mangle]
pub extern "C" fn st_ios_drive(config:*const c_char,request:*const c_char,root:*const c_char)->*mut c_char {
 guarded(|| match (input(config),input(request),input(root)) {
   (Ok(config),Ok(request),Ok(root))=>secret_tunnel_core::drive::execute(&config,&request,&root),
   _=>json!({"error":"Не удалось выполнить файловую операцию."}).to_string()
 })
}
#[no_mangle]
pub extern "C" fn st_ios_server_monitor(config:*const c_char,include_updates:i32)->*mut c_char {
    guarded(||match input(config) {
        Ok(config)=>secret_tunnel_core::monitor::inspect_json(&config,include_updates!=0),
        Err(_)=>json!({"error":"Не удалось получить состояние сервера."}).to_string()
    })
}
#[no_mangle]
pub extern "C" fn st_ios_drive_progress(cancel:i32)->*mut c_char {
 guarded(||{if cancel!=0{secret_tunnel_core::drive::cancel();} secret_tunnel_core::drive::progress()})
}

#[no_mangle]
pub extern "C" fn st_ios_drive_tunnel_active(active:i32){secret_tunnel_core::drive::tunnel_active(active!=0);}

#[no_mangle]
pub extern "C" fn st_ios_terminal_open(config:*const c_char,request:*const c_char)->*mut c_char {
 guarded(||match(input(config),input(request)){
  (Ok(c),Ok(r))=>secret_tunnel_core::terminal::open_json(&c,&r),
  _=>json!({"error":"Терминал недоступен."}).to_string()
 })
}
#[no_mangle]
pub extern "C" fn st_ios_terminal_action(request:*const c_char)->*mut c_char {
 guarded(||match input(request){Ok(r)=>secret_tunnel_core::terminal::action_json(&r),_=>json!({"error":"Терминал недоступен."}).to_string()})
}

#[no_mangle]
pub extern "C" fn st_ios_drive_control(root:*const c_char,request:*const c_char)->*mut c_char {
 guarded(||match (input(root),input(request)) {
   (Ok(root),Ok(request))=>secret_tunnel_core::drive::recovery::control(&root,&request),
   _=>json!({"error":"Drive recovery unavailable"}).to_string()
 })
}
#[no_mangle]
pub extern "C" fn st_ios_drive_transfer(config:*const c_char,root:*const c_char,generation:u64)->*mut c_char {
 guarded(||match (input(config),input(root)) {
   (Ok(config),Ok(root))=>secret_tunnel_core::drive::recovery::transfer(&config,&root,generation),
   _=>json!({"error":"Drive recovery unavailable"}).to_string()
 })
}

#[no_mangle]
pub extern "C" fn st_ios_drive_api(config:*const c_char,root:*const c_char,request:*const c_char)->*mut c_char {
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||match (input(config),input(root),input(request)) {
   (Ok(config),Ok(root),Ok(request))=>secret_tunnel_core::drive::api::dispatch(&config,&root,&request),
   _=>secret_tunnel_core::drive::api::response(Err(secret_tunnel_core::drive::api::ErrorCode::InvalidRequest.into()))
 }));
 output(result.unwrap_or_else(|_|secret_tunnel_core::drive::api::response(Err(secret_tunnel_core::drive::api::ErrorCode::Internal.into()))))
}

/// The UTF-8 snapshot is borrowed for the callback duration. Stop joins callbacks.
/// The platform must copy it before returning and keep context alive until stop.
#[no_mangle]
pub extern "C" fn st_ios_drive_observe(root:*const c_char,callback:Option<extern "C" fn(*const c_char,*mut std::ffi::c_void)>,context:*mut std::ffi::c_void)->u64 {
    std::panic::catch_unwind(||{
        let Ok(root)=input(root) else{return 0;};let Some(callback)=callback else{return 0;};
        // Opaque context is never dereferenced by Rust. The caller owns its lifetime.
        let context=context as usize;
        secret_tunnel_core::drive::events::start(std::path::Path::new(&root),move |snapshot|{
            let Ok(raw)=serde_json::to_string(&snapshot) else{return false;};
            let Ok(value)=CString::new(raw) else{return false;};
            callback(value.as_ptr(),context as *mut std::ffi::c_void);true
        }).unwrap_or(0)
    }).unwrap_or(0)
}
#[no_mangle]
pub extern "C" fn st_ios_drive_unobserve(handle:u64){secret_tunnel_core::drive::events::stop(handle);}

fn check_config(mut cfg:Config)->Result<String,String> {
    if cfg.name.is_empty(){cfg.name="iOS".into();}
    cfg.validate(false).map_err(|error|error.message)?;
    embedded_ssh::diagnose_server_with_options(EmbeddedServer {name:cfg.name,host:cfg.host,port:cfg.port,user:cfg.user,key_path:cfg.key_path,strict_host_key_checking:"yes".into()},EmbeddedOptions {host_key_sha256:Some(cfg.host_key_sha256),jumps:ssh_jumps(cfg.ssh_jumps)?,ssh_tuning:cfg.ssh_tuning,dns:cfg.dns,..Default::default()},cfg.check_agent.unwrap_or(true))
}

struct SessionBackend;
impl session_api::Backend for SessionBackend {
    fn start(&mut self,config:Config)->Result<(),session_api::ApiError>{start_config(config)}
    fn stop(&mut self){stop_native();}
    fn status(&mut self)->session_api::Status {let details=status_value();session_api::Status {snapshot:session_api::source().snapshot(),details}}
    fn check(&mut self,config:Config)->Result<String,session_api::ApiError>{check_config(config).map_err(session_api::ApiError::operation)}
}
#[no_mangle]
pub extern "C" fn st_ios_session_api(request:*const c_char)->*mut c_char {
    output(std::panic::catch_unwind(||match input(request){Ok(raw)=>session_api::dispatch(&raw,&mut SessionBackend),Err(_)=>session_api::response(Err(session_api::ErrorCode::InvalidRequest.into()))}).unwrap_or_else(|_|session_api::response(Err(session_api::ErrorCode::Internal.into()))))
}
/// Callback bytes are borrowed. Unsubscribe joins before the caller releases context.
#[no_mangle]
pub extern "C" fn st_ios_session_observe(callback:Option<extern "C" fn(*const c_char,*mut std::ffi::c_void)>,context:*mut std::ffi::c_void)->u64 {
    std::panic::catch_unwind(||{
        let Some(callback)=callback else{return 0;};let context=context as usize;
        session_api::events::start(move|snapshot|{
            let Ok(raw)=serde_json::to_string(&snapshot) else{return false;};let Ok(raw)=CString::new(raw) else{return false;};
            callback(raw.as_ptr(),context as *mut std::ffi::c_void);true
        }).unwrap_or(0)
    }).unwrap_or(0)
}
#[no_mangle]
pub extern "C" fn st_ios_session_unobserve(handle:u64){session_api::events::stop(handle);}

#[no_mangle]
pub extern "C" fn st_ios_recovery_policy(request: *const c_char) -> *mut c_char {
    output(std::panic::catch_unwind(|| match input(request) {
        Ok(raw) => secret_tunnel_core::recovery_policy::dispatch(&raw),
        Err(_) => secret_tunnel_core::recovery_policy::dispatch("{}"),
    }).unwrap_or_else(|_| secret_tunnel_core::recovery_policy::dispatch("{}")))
}

#[no_mangle]
pub extern "C" fn st_ios_terminal_api(config:*const c_char,request:*const c_char)->*mut c_char {
    let reply=std::panic::catch_unwind(||match (input(config),input(request)) {
        (Ok(config),Ok(request))=>secret_tunnel_core::terminal::dispatch_endpoint(&config,&request),
        _=>secret_tunnel_core::terminal::response(Err(session_api::ErrorCode::InvalidRequest.into())),
    }).unwrap_or_else(|_|secret_tunnel_core::terminal::response(Err(session_api::ErrorCode::Internal.into())));
    output(reply)
}
