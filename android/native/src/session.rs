//! JNI adapter for the shared typed session contract; VpnService still owns protect().
use super::*;
struct Backend<'a, 'local> {
    env: &'a mut JNIEnv<'local>,
    service: JObject<'local>,
}
impl session_api::Backend for Backend<'_, '_> {
    fn start(&mut self, config: Config) -> Result<(), session_api::ApiError> {
        if self.service.is_null() {
            return Err(session_api::ErrorCode::InvalidRequest.into());
        }
        start_config(self.env, config, &self.service)
    }
    fn stop(&mut self) {
        stop_native();
    }
    fn status(&mut self) -> session_api::Status {
        let details = status_value(false);
        session_api::Status {
            snapshot: session_api::source().snapshot(),
            details,
        }
    }
    fn monitor_status(&mut self) -> session_api::Status {
        let details = status_value(true);
        session_api::Status {
            snapshot: session_api::source().snapshot(),
            details,
        }
    }
    fn check(&mut self, config: Config) -> Result<String, session_api::ApiError> {
        check_config(config).map_err(session_api::ApiError::operation)
    }
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_sessionApi<'local>(
    mut env: JNIEnv<'local>,
    _: JObject<'local>,
    request: JString<'local>,
    service: JObject<'local>,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let raw: String = match env.get_string(&request) {
            Ok(raw) => raw.into(),
            Err(_) => {
                return session_api::response(Err(session_api::ErrorCode::InvalidRequest.into()))
            }
        };
        session_api::dispatch(
            &raw,
            &mut Backend {
                env: &mut env,
                service,
            },
        )
    }))
    .unwrap_or_else(|_| session_api::response(Err(session_api::ErrorCode::Internal.into())));
    output(&mut env, result)
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_sessionObserve(
    env: JNIEnv,
    _: JObject,
    callback: JObject,
) -> jni::sys::jlong {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let vm = env.get_java_vm().ok()?;
        let callback = env.new_global_ref(callback).ok()?;
        session_api::events::start(move |snapshot| {
            let Ok(mut env) = vm.attach_current_thread() else {
                return false;
            };
            let Ok(raw) = serde_json::to_string(&secret_tunnel_core::diagnostics::event(&snapshot)) else {
                return false;
            };
            let Ok(raw) = env.new_string(raw) else {
                return false;
            };
            let raw = JObject::from(raw);
            let result = env
                .call_method(
                    callback.as_obj(),
                    "onSessionSnapshot",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&raw)],
                )
                .is_ok();
            if env.exception_check().unwrap_or(true) {
                let _ = env.exception_clear();
                return false;
            }
            result
        })
        .ok()
    }))
    .ok()
    .flatten()
    .unwrap_or(0) as jni::sys::jlong
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_sessionUnobserve(
    _: JNIEnv,
    _: JObject,
    handle: jni::sys::jlong,
) {
    session_api::events::stop(handle as u64);
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_recoveryPolicy(
    mut env: JNIEnv,
    _: JObject,
    request: JString,
) -> jstring {
    let raw: String = match env.get_string(&request) {
        Ok(value) => value.into(),
        Err(_) => {
            return output(
                &mut env,
                secret_tunnel_core::recovery_policy::dispatch("{}"),
            )
        }
    };
    let reply = std::panic::catch_unwind(|| secret_tunnel_core::recovery_policy::dispatch(&raw))
        .unwrap_or_else(|_| secret_tunnel_core::recovery_policy::dispatch("{}"));
    output(&mut env, reply)
}
