use jni::{
    objects::{JCharArray, JObject, JString, JValue},
    sys::jstring,
    JNIEnv,
};
use secret_tunnel_core::release_trust;
use secret_tunnel_core::profile_exchange;
use secret_tunnel_core::embedded_ssh::{
    self, PriorityUdpRouter, EmbeddedJump, EmbeddedOptions, EmbeddedProxy, EmbeddedServer,
    EmbeddedTunnelHandle, FlowWindow,
};
use serde::Deserialize;
use serde_json::json;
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

#[derive(Default)]
struct State {
    tunnel: Option<Session>,
    starting: bool,
    error: String,
    totals: (u64, u64),
    transport: Option<embedded_ssh::TransportSnapshot>,
    checks: Arc<secret_tunnel_core::connection_checks::Checks>,
    socks_port: u16,
    observations: Arc<secret_tunnel_core::connection_observations::Journal>,
    failover: secret_tunnel_core::failover::Failover,
}

struct Session {
    primary: EmbeddedTunnelHandle,
    priority: Option<EmbeddedTunnelHandle>,
    priority_error: Option<String>,
}

impl Session {
    fn totals(&self) -> (u64, u64) {
        let (rx, tx) = self.primary.traffic_totals();
        let (priority_rx, priority_tx) = self.priority.as_ref()
            .map(EmbeddedTunnelHandle::traffic_totals).unwrap_or_default();
        (rx.saturating_add(priority_rx), tx.saturating_add(priority_tx))
    }

    fn stop(self) -> embedded_ssh::TransportSnapshot {
        if let Some(priority) = self.priority {
            priority.stop();
        }
        self.primary.stop_with_stats()
    }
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

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_observations(mut env: JNIEnv, _: JObject, action: JString, reveal: jni::sys::jboolean) -> jstring {
    let result=(||->Result<String,String>{
        let action:String=env.get_string(&action).map_err(|e|e.to_string())?.into();
        let journal=state().lock().unwrap().observations.clone();
        journal.configure(&action)?;
        serde_json::to_string(&journal.snapshot(reveal!=0)).map_err(|e|e.to_string())
    })();
    output(&mut env,result.unwrap_or_else(|e|json!({"error":e}).to_string()))
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_observationToken(_: JNIEnv, _: JObject) -> jni::sys::jlong {
    state().lock().unwrap().observations.token().min(i64::MAX as u64) as i64
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_observeVpn(mut env: JNIEnv, _: JObject, session: jni::sys::jlong, token: jni::sys::jlong, batch: JString) {
    let _=(||->Result<(),String>{
        let raw:String=env.get_string(&batch).map_err(|e|e.to_string())?.into();
        if raw.len()>16_384 {return Err("Observation batch too large".into())}
        let rows:secret_tunnel_core::connection_observations::VpnBatch=serde_json::from_str(&raw).map_err(|e|e.to_string())?;
        let s=state().lock().unwrap();
        if s.tunnel.is_none() || !s.error.is_empty() || session<0 || s.observations.session_id()!=session as u64 {return Ok(())}
        s.observations.current_scope().vpn_batch(token as u64,rows);
        Ok(())
    })();
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_configureFailover(_: JNIEnv, _: JObject, enabled: jni::sys::jboolean) {
    state().lock().unwrap().failover=secret_tunnel_core::failover::Failover::new(enabled!=0);
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_failoverEvent(_: JNIEnv, _: JObject, kind: jni::sys::jint, now: jni::sys::jlong, retryable: jni::sys::jboolean) -> jni::sys::jint {
    let mut s=state().lock().unwrap();let now=now.max(0) as u64;
    match kind {
        1 => { s.failover.failed(retryable != 0, now); }
        2 => s.failover.healthy(now),
        3 if retryable != 0 => { s.failover.established_heartbeat_timeout(now); }
        _ => {}
    }
    i32::from(s.failover.backup)
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_verifyRoute(mut env: JNIEnv, _: JObject) -> jstring {
    let (port,dns)={let s=state().lock().unwrap(); (s.socks_port,s.tunnel.as_ref().map(|t|t.primary.dns_policy()).unwrap_or_default())};
    let error=secret_tunnel_core::connection_checks::verify_route_with_dns(([127,0,0,1],port).into(),true,dns).err().unwrap_or_default();
    output(&mut env,error)
}

fn output(env: &mut JNIEnv, value: String) -> jstring {
    env.new_string(value)
        .map(JString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_keyState(mut env: JNIEnv, _: JObject, path: JString) -> jstring {
    let result = (|| -> Result<String, String> {
        let path: String = env.get_string(&path).map_err(|_| "Не удалось прочитать путь ключа")?.into();
        serde_json::to_string(&embedded_ssh::identity::inspect(std::path::Path::new(&path))?).map_err(|_| "Не удалось получить состояние ключа".into())
    })();
    output(&mut env, result.unwrap_or_else(|error| json!({"error":error}).to_string()))
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_keyUnlock(mut env: JNIEnv, _: JObject, path: JString, phrase: JCharArray) -> jstring {
    let result = (|| -> Result<String, String> {
        use zeroize::Zeroizing;
        let length = env.get_array_length(&phrase).map_err(|_| "Не удалось прочитать парольную фразу")?;
        if !(1..=16_384).contains(&length) { return Err("Введите парольную фразу длиной до 16384 байт.".into()); }
        let mut chars = Zeroizing::new(vec![0u16; length as usize]);
        env.get_char_array_region(&phrase, 0, &mut chars).map_err(|_| "Не удалось прочитать парольную фразу")?;
        let phrase = Zeroizing::new(String::from_utf16(&chars).map_err(|_| "Некорректный текст парольной фразы")?);
        let path: String = env.get_string(&path).map_err(|_| "Не удалось прочитать путь ключа")?.into();
        serde_json::to_string(&embedded_ssh::identity::unlock(std::path::Path::new(&path), &phrase)?).map_err(|_| "Не удалось получить состояние ключа".into())
    })();
    output(&mut env, result.unwrap_or_else(|error| json!({"error":error}).to_string()))
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_keyForget(mut env: JNIEnv, _: JObject, fingerprint: JString) -> jstring {
    let result = (|| -> Result<(), String> {
        let fingerprint: String = env.get_string(&fingerprint).map_err(|_| "Не удалось прочитать отпечаток ключа")?.into();
        embedded_ssh::identity::forget(&fingerprint)
    })();
    output(&mut env, result.map(|_| "{}".to_owned()).unwrap_or_else(|error| json!({"error":error}).to_string()))
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_hosting(mut env: JNIEnv, _: JObject, request: JString, cache_dir: JString, vpn_active: jni::sys::jboolean) -> jstring {
    let result = (|| -> Result<String, String> {
        let raw: String = env.get_string(&request).map_err(|e| e.to_string())?.into();
        let dir: String = env.get_string(&cache_dir).map_err(|e| e.to_string())?.into();
        Ok(secret_tunnel_core::hosting_catalog::request(&raw, std::path::Path::new(&dir), vpn_active != 0))
    })();
    output(&mut env, result.unwrap_or_else(|error| json!({"error":error}).to_string()))
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_deviceAccess(
    mut env: JNIEnv, _: JObject, config: JString, request: JString, installation: JString,
) -> jstring {
    let result = (|| -> Result<serde_json::Value, String> {
        let raw: String = env.get_string(&config).map_err(|e| e.to_string())?.into();
        let request: String = env.get_string(&request).map_err(|e| e.to_string())?.into();
        // This envelope is available only to the non-exported device screen.
        let mut config:serde_json::Value=serde_json::from_str(&raw).map_err(|e|e.to_string())?;
        let controls=config.as_object_mut().and_then(|o|o.remove("relay_controls"));
        let raw=config.to_string();
        let cfg = Config::parse(&raw, "Android").map_err(|e| e.message)?;
        cfg.validate(false).map_err(|e| e.message)?;
        let server = EmbeddedServer {
            name: cfg.name, host: cfg.host, port: cfg.port, user: cfg.user,
            key_path: cfg.key_path, strict_host_key_checking: "yes".into(),
        };
        let mut relay_controls=vec![None;cfg.ssh_jumps.len()];
        if let Some(value)=controls {
            let entries:Vec<Option<JumpConfig>>=serde_json::from_value(value).map_err(|e|e.to_string())?;
            if entries.len()!=relay_controls.len(){return Err("Проверьте цепочку серверов".into())}
            for (slot,entry) in relay_controls.iter_mut().zip(entries){
                if let Some(hop)=entry { *slot=ssh_jumps(vec![hop])?.pop(); }
            }
        }
        let options = EmbeddedOptions {
            host_key_sha256: Some(cfg.host_key_sha256),
            jumps: ssh_jumps(cfg.ssh_jumps)?, ..Default::default()
        };
        let dir: String = env.get_string(&installation).map_err(|e| e.to_string())?.into();
        let mut reply = embedded_ssh::devices::manage_installed(&relay_controls,server, options, &request, (!dir.is_empty()).then(|| std::path::Path::new(&dir)))?;
        if let Some(fields) = reply.as_object_mut() { fields.remove("qr_svg"); }
        Ok(reply)
    })();
    output(&mut env, result.unwrap_or_else(|error| json!({"error":error})).to_string())
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_transferExport(mut env: JNIEnv, _: JObject, document: JString) -> jstring {
    let result = (|| -> Result<String, String> {
        let raw: String = env.get_string(&document).map_err(|e| e.to_string())?.into();
        profile_exchange::export(&raw)
    })();
    output(&mut env, result.unwrap_or_else(|error| json!({"error":error}).to_string()))
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_transferUnlock(mut env: JNIEnv, _: JObject, payload: JString, code: JString, preview: jni::sys::jboolean, installation: JString) -> jstring {
    let result = (|| -> Result<String, String> {
        let payload: String = env.get_string(&payload).map_err(|e| e.to_string())?.into();
        let code: String = env.get_string(&code).map_err(|e| e.to_string())?.into();
        let dir: String = env.get_string(&installation).map_err(|e| e.to_string())?.into();
        profile_exchange::open_installed(&payload, &code, preview != 0, (!dir.is_empty()).then(|| std::path::Path::new(&dir)))
    })();
    output(&mut env, result.unwrap_or_else(|error| json!({"error":error}).to_string()))
}
fn start(env: &mut JNIEnv, config: JString, service: JObject) -> Result<(), String> {
    let raw: String = env.get_string(&config).map_err(|e| e.to_string())?.into();
    let cfg=Config::parse(&raw,"Android").map_err(|error|error.message)?;
    start_config(env,cfg,&service).map_err(|error|error.message)
}
fn start_config(env:&mut JNIEnv, mut cfg:Config, service:&JObject)->Result<(),session_api::ApiError> {
    cfg.validate(true)?;
    if cfg.name.is_empty(){cfg.name="Android".into();}
    if cfg.host.trim().is_empty()
        || cfg.user.trim().is_empty()
        || cfg.port == 0
        || cfg.socks_port == 0
    {
        return Err("Укажите сервер, пользователя и порты 1–65535".into());
    }
    let jumps = session_api::jumps(cfg.ssh_jumps)?;
    // Keep build-time overrides exact for comparisons using identical APKs.
    let build_kib = option_env!("ST_ANDROID_UDP_RECEIVE_KIB");
    let build_slots = option_env!("ST_ANDROID_UDP_RECEIVE_SLOTS");
    let udp_receive_kib = build_kib
        .unwrap_or("1024")
        .parse::<usize>()
        .ok()
        .filter(|kib| (64..=1024).contains(kib))
        .ok_or("Некорректный размер окна UDP в сборке")?;
    let udp_receive_slots = build_slots
        .unwrap_or("512")
        .parse()
        .map_err(|_| "Некорректный лимит UDP-слотов в сборке")?;
    {
        let mut s = state().lock().map_err(|e| e.to_string())?;
        if s.starting || s.tunnel.is_some() {
            return Err(session_api::ErrorCode::Busy.into());
        }
        s.starting = true;
        s.error.clear();
        if cfg.new_session {
            s.totals = (0, 0);
            s.transport = None;
        }
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    session_api::source().begin(generation,cfg.new_session,cfg.dns.clone());
    if cfg.new_session {
        logs().lock().unwrap().clear();
    }
    *observed().lock().unwrap() = None;
    let result = (|| {
        let vm = Arc::new(env.get_java_vm().map_err(|e| e.to_string())?);
        let service = env.new_global_ref(service).map_err(|e| e.to_string())?;
        let protect = Arc::new(move |fd: i32| {
            vm.attach_current_thread()
                .ok()
                .and_then(|mut env| {
                    env.call_method(service.as_obj(), "bindSshSocket", "(I)Z", &[JValue::Int(fd)])
                        .ok()
                })
                .and_then(|v| v.z().ok())
                .unwrap_or(false)
        });
        let priority_router = (cfg.priority_udp_ssh && cfg.ssh_tuning.tcp_interactive_bytes == Some(64 * 1024))
            .then(PriorityUdpRouter::default);
        let server = EmbeddedServer {
                name: cfg.name,
                host: cfg.host,
                port: cfg.port,
                user: cfg.user,
                key_path: cfg.key_path,
                strict_host_key_checking: "yes".into(),
        };
        let observation_route = jumps.iter().map(|j|j.server.name.clone()).chain(std::iter::once(server.name.clone())).collect();
        let observation_scope = state().lock().unwrap().observations.begin_session(observation_route, false);
        let options = EmbeddedOptions {
            host_key_rejected: None,
            on_exit:Some(Arc::new(move|code|session_api::source().failed(generation,code))),
            terminal_session: false,
            security_observer: None,
            dns: cfg.dns,
            observations: Some(observation_scope),
            host_key_sha256: Some(cfg.host_key_sha256),
            observed_host_key: Some(observed()),
            protect_socket: Some(protect),
            jumps,
            ssh_tuning: cfg.ssh_tuning,
            probe_ipv6: true,
            udp_receive_window: Some(cfg.udp_receive_window.unwrap_or(FlowWindow {
                bytes: udp_receive_kib * 1024,
                slots: udp_receive_slots,
            })),
            cap_default_udp_receive_slots: cfg.udp_receive_window.is_none()
                && build_kib.is_none()
                && build_slots.is_none(),
            agent_udp_receive_window: cfg.agent_udp_receive_window,
            bind_physical_interface: false,
            route_note: None,
            max_connections: if cfg.max_connections == 0 {
                512
            } else {
                cfg.max_connections.clamp(64, 2048)
            },
            priority_udp: priority_router.clone(),
        };
        let cancelled = || GENERATION.load(Ordering::SeqCst) != generation;
        let primary = embedded_ssh::start_typed_cancellable(
            server.clone(),
            EmbeddedProxy {
                host: "127.0.0.1".into(),
                port: cfg.socks_port,
            },
            logs(),
            options.clone(),
            &cancelled,
        )?;
        let mut session = Session { primary, priority: None, priority_error: None };
        if let Some(router) = priority_router {
            let result = if session.primary.priority_udp_port().is_some() {
                {
                    let mut priority_options=options;priority_options.on_exit=None;
                    embedded_ssh::start_priority_udp_transport(server, logs(), priority_options, &cancelled)
                }
            } else {
                Err("Локальный SOCKS для второго SSH недоступен".into())
            };
            match result {
                Ok(priority) => {
                    router.attach(&priority);
                    secret_tunnel_core::log_line(&logs(), "Отдельный SSH для UDP подключён");
                    session.priority = Some(priority);
                }
                Err(error) => {
                    secret_tunnel_core::log_line(&logs(), format!("UDP отмеченных приложений через основной SSH: {error}"));
                    session.priority_error = Some(error);
                }
            }
        }
        Ok::<_, session_api::ApiError>(session)
    })();
    let mut s = state().lock().map_err(|e| e.to_string())?;
    s.starting = false;
    if GENERATION.load(Ordering::SeqCst)!=generation {session_api::source().finish_stop(GENERATION.load(Ordering::SeqCst));}
    match result {
        Ok(tunnel) if GENERATION.load(Ordering::SeqCst) == generation => {
            session_api::source().connected(generation,tunnel.primary.dns_policy());
            s.tunnel = Some(tunnel);
            s.socks_port = cfg.socks_port;
            s.checks = Default::default();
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
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_start(
    mut env: JNIEnv,
    _this: JObject,
    config: JString,
    service: JObject,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        start(&mut env, config, service)
    }))
    .unwrap_or_else(|_| Err("Ошибка Rust SSH".into()));
    output(
        &mut env,
        match result {
            Ok(()) => String::new(),
            Err(e) => e,
        },
    )
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_cancel(
    _env: JNIEnv,
    _this: JObject,
) {
    let generation=GENERATION.fetch_add(1, Ordering::SeqCst)+1;
    session_api::source().stopping(generation);
}
fn stop_native() {
    let generation=GENERATION.fetch_add(1, Ordering::SeqCst)+1;
    session_api::source().stopping(generation);
    let tunnel = {
        let mut s = state().lock().unwrap_or_else(|e|e.into_inner());
        s.checks = Default::default();
        s.socks_port = 0;
        s.observations.end_session();
        let t = s.tunnel.take();
        if let Some(t) = &t {
            let (rx, tx) = t.totals();
            s.totals.0 = s.totals.0.saturating_add(rx);
            s.totals.1 = s.totals.1.saturating_add(tx);
        }
        t
    };
    if let Some(tunnel) = tunnel {
        let transport = tunnel.stop();
        state().lock().unwrap().transport = Some(transport);
    }
    if !state().lock().unwrap_or_else(|e|e.into_inner()).starting {session_api::source().finish_stop(generation);}

}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_stop(_:JNIEnv,_:JObject){stop_native();}
fn status_value(monitor: bool)->serde_json::Value {
    let mut s = state().lock().unwrap();
    if let Some(error) = s.tunnel.as_ref().and_then(|t| t.primary.try_wait_typed()) {
        session_api::source().failed(GENERATION.load(Ordering::SeqCst),error.code);
        s.error = error.message;
    }
    if let Some(tunnel) = s.tunnel.as_mut() {
        if tunnel.priority_error.is_none() {
            if let Some(error) = tunnel.priority.as_ref().and_then(EmbeddedTunnelHandle::try_wait) {
                secret_tunnel_core::log_line(&logs(), format!("UDP отмеченных приложений через основной SSH: {error}"));
                tunnel.priority_error = Some(error);
            }
        }
    }
    let current = s
        .tunnel
        .as_ref()
        .map(Session::totals)
        .unwrap_or_default();
    let totals = (
        s.totals.0.saturating_add(current.0),
        s.totals.1.saturating_add(current.1),
    );
    let stats = s
        .tunnel
        .as_ref()
        .map(|t| t.primary.transport_stats())
        .or_else(|| s.transport.clone())
        .unwrap_or_default();
    let running = s.tunnel.is_some() && s.error.is_empty();
    let checks = if running { s.checks.snapshot() } else { Default::default() };
    session_api::source().measured(GENERATION.load(Ordering::SeqCst),totals.0,totals.1,checks.probes());
    if monitor {
        // Keep the worker result, probe history and both refusal counters on
        // every poll. Skip serializing logs and inspecting the SSH socket.
        return json!({
            "error":s.error, "checks":checks,
            "transport":{"rejected":stats.rejected,
                         "server":stats.peer.as_ref().map(|p|json!({"rejected":p.rejected}))}
        });
    }
    let peer=stats.peer.as_ref().map(|p|json!({"active":p.active,"peak":p.peak,"limit":p.limit,"rejected":p.rejected,"udp_drops":p.udp_drops,"last_udp_error":p.last_udp_error,"protocol_errors":p.protocol_errors,"diagnostics":p.diagnostics,
        "receive_queue_bytes":p.receive_queue_bytes,"receive_queue_peak":p.receive_queue_peak,"receive_budget":p.receive_budget,"send_queue_bytes":p.send_queue_bytes,"send_queue_peak":p.send_queue_peak,"send_budget":p.send_budget}));
    let priority = s.tunnel.as_ref().filter(|t| running && (t.priority.is_some() || t.priority_error.is_some()));
    let separate = priority.is_some_and(|t| t.priority.is_some() && t.priority_error.is_none());
    let transport = json!({"version":3,"ssh_channels":u8::from(running)+u8::from(separate),"active":stats.active,"peak":stats.peak,"limit":stats.limit,"rejected":stats.rejected,"server":peer,"peer_udp_window":stats.peer_udp_window,
        "receive_queue_bytes":stats.receive_queue_bytes,"receive_queue_peak":stats.receive_queue_peak,"receive_budget":stats.receive_budget,
        "send_queue_bytes":stats.send_queue_bytes,"send_queue_peak":stats.send_queue_peak,"send_budget":stats.send_budget,
        "frames_tx":stats.frames_tx,"frames_rx":stats.frames_rx,"write_batches":stats.write_batches,"udp_drops":stats.udp_drops,"protocol_errors":stats.protocol_errors,"diagnostics":stats.diagnostics});
    let mut transport = transport;
    transport["ssh"] = json!(s.tunnel.as_ref().map(|t| t.primary.ssh_stats()));
    let priority_status = priority.map(|t| {
        let (rx, tx) = t.priority.as_ref().map(EmbeddedTunnelHandle::traffic_totals).unwrap_or_default();
        json!({"separate":separate,"error":t.priority_error,"port":t.primary.priority_udp_port(),"rx":rx,"tx":tx,"health":t.priority.as_ref().filter(|_|separate).map(EmbeddedTunnelHandle::transport_health),"security":t.priority.as_ref().filter(|_|separate).map(EmbeddedTunnelHandle::ssh_security)})
    });
    let health = running.then(|| embedded_ssh::transport_health::TransportHealth::from(&stats));
    json!({"ssh_security":s.tunnel.as_ref().filter(|_|running).map(|t|t.primary.ssh_security()),"running":running,"starting":s.starting,"error":s.error,"rx":totals.0,"tx":totals.1,"transport":transport,"health":health,"observation_session":s.observations.session_id(),"failover":{"enabled":s.failover.enabled,"backup":s.failover.backup,"switches":s.failover.switches},"agent":s.tunnel.as_ref().map(|t|t.primary.agent_summary()),"ipv6_supported":running && s.tunnel.as_ref().and_then(|t|t.primary.ipv6_supported()).unwrap_or(false),"ipv6":s.tunnel.as_ref().and_then(|t|t.primary.ipv6_status()),"checks":checks,"dns":s.tunnel.as_ref().map(|t|t.primary.dns_policy()),"priority_udp_ssh":priority_status,"observed_host_key":*observed().lock().unwrap(),"logs":*logs().lock().unwrap()})
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_status(mut env:JNIEnv,_:JObject)->jstring {output(&mut env,status_value(false).to_string())}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_checkConnection(
    mut env: JNIEnv,
    _this: JObject,
) -> jstring {
    let state = state().lock().unwrap();
    let result = if state.tunnel.is_some() && state.error.is_empty() {
        state.checks.start_with_dns(([127, 0, 0, 1], state.socks_port).into(), true, state.tunnel.as_ref().unwrap().primary.dns_policy())
            .err().map(|error| error.to_string()).unwrap_or_default()
    } else {
        "Сначала подключите SSH".into()
    };
    output(&mut env, result)
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_trafficTotals(
    env: JNIEnv,
    _: JObject,
) -> jni::sys::jlongArray {
    let totals = {
        let s = state().lock().unwrap();
        let current = s.tunnel.as_ref().map(Session::totals).unwrap_or_default();
        [s.totals.0.saturating_add(current.0) as i64, s.totals.1.saturating_add(current.1) as i64]
    };
    let Ok(array) = env.new_long_array(2) else { return std::ptr::null_mut() };
    if env.set_long_array_region(&array, 0, &totals).is_err() {
        return std::ptr::null_mut();
    }
    array.into_raw()
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_probe(
    mut env: JNIEnv,
    _: JObject,
    config: JString,
) -> jstring {
    let result = (|| -> Result<String, String> {
        let raw: String = env.get_string(&config).map_err(|e| e.to_string())?.into();
        let cfg: ProbeConfig = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if cfg.host.trim().is_empty() || cfg.port == 0 {
            return Err("Invalid server address or port".into());
        }
        embedded_ssh::probe_server(&cfg.host, cfg.port, ssh_jumps(cfg.ssh_jumps)?)
    })();
    output(
        &mut env,
        match result {
            Ok(pin) => json!({"fingerprint":pin}).to_string(),
            Err(e) => json!({"error":e}).to_string(),
        },
    )
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_checkServer(
    mut env: JNIEnv,
    _: JObject,
    config: JString,
) -> jstring {
    let result = (|| -> Result<String, String> {
        let raw: String = env.get_string(&config).map_err(|e| e.to_string())?.into();
        let cfg: Config = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if cfg.host.trim().is_empty()
            || cfg.user.trim().is_empty()
            || cfg.port == 0
            || cfg.host_key_sha256.is_empty()
        {
            return Err("Укажите сервер, ключ и подтверждённый отпечаток".into());
        }
        embedded_ssh::diagnose_server_with_options(
            EmbeddedServer {
                name: cfg.name,
                host: cfg.host,
                port: cfg.port,
                user: cfg.user,
                key_path: cfg.key_path,
                strict_host_key_checking: "yes".into(),
            },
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
    output(
        &mut env,
        match result {
            Ok(summary) => json!({"ok":true,"summary":summary}).to_string(),
            Err(error) => json!({"ok":false,"error":error}).to_string(),
        },
    )
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_verifyRelease(
    mut env: JNIEnv, _: JObject, sums: JString, signature: JString, version: JString,
) -> jstring {
    let result = (|| -> Result<String, String> {
        let sums: String = env.get_string(&sums).map_err(|e| e.to_string())?.into();
        let signature: String = env.get_string(&signature).map_err(|e| e.to_string())?.into();
        let version: String = env.get_string(&version).map_err(|e| e.to_string())?.into();
        Ok(release_trust::verification_json(&sums, &signature, &version))
    })();
    output(&mut env, result.unwrap_or_else(|e| json!({"error":e}).to_string()))
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_verifyReleaseFile(
    mut env: JNIEnv, _: JObject, path: JString, version: JString, name: JString,
) -> jstring {
    let result = (|| -> Result<(), String> {
        let path: String = env.get_string(&path).map_err(|e| e.to_string())?.into();
        let version: String = env.get_string(&version).map_err(|e| e.to_string())?.into();
        let name: String = env.get_string(&name).map_err(|e| e.to_string())?.into();
        release_trust::verify_file(std::path::Path::new(&path), &version, &name, 128 * 1024 * 1024)?;
        Ok(())
    })();
    output(&mut env, match result { Ok(()) => json!({"ok":true}).to_string(), Err(e) => json!({"error":e}).to_string() })
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_manageAgent(
    mut env: JNIEnv,
    _: JObject,
    config: JString,
    version: JString,
    archive: JString,
) -> jstring {
    let run=|| -> Result<String,()> {
        let config:String=env.get_string(&config).map_err(|_|())?.into();
        let version:String=env.get_string(&version).map_err(|_|())?.into();
        let archive:String=env.get_string(&archive).map_err(|_|())?.into();
        Ok(secret_tunnel_core::server_api::legacy_agent(&config,&version,&archive,false))
    };
    let reply=std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).ok().and_then(Result::ok)
        .unwrap_or_else(||json!({"error":"Не удалось обработать ответ ядра."}).to_string());
    output(&mut env,reply)
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_generateKey(
    mut env: JNIEnv,
    _: JObject,
) -> jstring {
    let result =
        (|| -> Result<String, String> {
            use russh::keys::ssh_key::{Algorithm, LineEnding, PrivateKey};
            let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
                .map_err(|e| e.to_string())?;
            Ok(json!({"private":key.to_openssh(LineEnding::LF).map_err(|e| e.to_string())?.as_str(),
            "public":key.public_key().to_openssh().map_err(|e| e.to_string())?}).to_string())
        })();
    output(
        &mut env,
        result.unwrap_or_else(|e| json!({"error":e}).to_string()),
    )
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_enrollPassword(
    mut env: JNIEnv,
    _: JObject,
    config: JString,
    password: JString,
) -> jstring {
    let result = (|| -> Result<(), String> {
        let raw: String = env.get_string(&config).map_err(|e| e.to_string())?.into();
        let cfg: Config = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let password: String = env.get_string(&password).map_err(|e| e.to_string())?.into();
        if cfg.host.trim().is_empty() || cfg.user.trim().is_empty() || cfg.port == 0 || !cfg.ssh_jumps.is_empty() {
            return Err("Укажите адрес, SSH-порт и пользователя для прямого подключения".into());
        }
        embedded_ssh::setup::enroll_password(EmbeddedServer {
            name: cfg.name, host: cfg.host, port: cfg.port, user: cfg.user,
            key_path: cfg.key_path, strict_host_key_checking: "yes".into(),
        }, cfg.host_key_sha256, password, false)
    })();
    output(&mut env, result.err().map(|e| embedded_ssh::setup::friendly_error(&e)).unwrap_or_default())
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_registerKey(
    mut env: JNIEnv,
    _: JObject,
    config: JString,
    public: JString,
) -> jstring {
    let result = (|| -> Result<(), String> {
        let raw: String = env.get_string(&config).map_err(|e| e.to_string())?.into();
        let cfg: Config = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let public: String = env.get_string(&public).map_err(|e| e.to_string())?.into();
        let jumps = ssh_jumps(cfg.ssh_jumps)?;
        let mut server = EmbeddedServer {
            name: cfg.name,
            host: cfg.host,
            port: cfg.port,
            user: cfg.user,
            key_path: cfg.key_path,
            strict_host_key_checking: "yes".into(),
        };
        embedded_ssh::register_device_key(server.clone(), cfg.host_key_sha256.clone(), public, jumps.clone())?;
        if cfg.device_key_path.is_empty() {
            return Err("Missing device key verification path".into());
        }
        server.key_path = cfg.device_key_path;
        embedded_ssh::verify_login(server, cfg.host_key_sha256, jumps)
    })();
    output(&mut env, result.err().unwrap_or_default())
}

mod drive;

fn check_config(mut cfg:Config)->Result<String,String> {
    if cfg.name.is_empty(){cfg.name="Android".into();}
    cfg.validate(false).map_err(|error|error.message)?;
    embedded_ssh::diagnose_server_with_options(EmbeddedServer {name:cfg.name,host:cfg.host,port:cfg.port,user:cfg.user,key_path:cfg.key_path,strict_host_key_checking:"yes".into()},EmbeddedOptions {host_key_sha256:Some(cfg.host_key_sha256),jumps:ssh_jumps(cfg.ssh_jumps)?,ssh_tuning:cfg.ssh_tuning,dns:cfg.dns,..Default::default()},cfg.check_agent.unwrap_or(true))
}

mod session;

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_terminalApi(mut env:JNIEnv,_:JObject,config:JString,request:JString)->jstring {
    let run=|| -> Result<String,secret_tunnel_core::session_api::ApiError> {
        let config:String=env.get_string(&config).map_err(|_|secret_tunnel_core::session_api::ErrorCode::InvalidRequest)?.into();
        let request:String=env.get_string(&request).map_err(|_|secret_tunnel_core::session_api::ErrorCode::InvalidRequest)?.into();
        Ok(secret_tunnel_core::terminal::dispatch_endpoint(&config,&request))
    };
    let reply=std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_|Err(secret_tunnel_core::session_api::ErrorCode::Internal.into()))
        .unwrap_or_else(|error|secret_tunnel_core::terminal::response(Err(error)));
    output(&mut env,reply)
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_serverApi(mut env:JNIEnv,_:JObject,config:JString,request:JString,archive:JString)->jstring {
    let run=|| -> Result<String,secret_tunnel_core::session_api::ApiError> {
        let config:String=env.get_string(&config).map_err(|_|secret_tunnel_core::session_api::ErrorCode::InvalidRequest)?.into();
        let request:String=env.get_string(&request).map_err(|_|secret_tunnel_core::session_api::ErrorCode::InvalidRequest)?.into();
        let archive:String=env.get_string(&archive).map_err(|_|secret_tunnel_core::session_api::ErrorCode::InvalidRequest)?.into();
        Ok(secret_tunnel_core::server_api::dispatch(&config,&request,&archive))
    };
    let reply=std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_|Err(secret_tunnel_core::session_api::ErrorCode::Internal.into()))
        .unwrap_or_else(|error|secret_tunnel_core::server_api::failure(error,None));
    output(&mut env,reply)
}
