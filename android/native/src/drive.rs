use jni::{
    objects::{JObject, JString},
    sys::jstring,
    JNIEnv,
};
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_serverMonitor(
    mut env: JNIEnv, _: JObject, config: JString, include_updates: jni::sys::jboolean,
) -> jstring {
    let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let config:String=env.get_string(&config).map_err(|_|())?.into();
        Ok::<_,()>(secret_tunnel_core::monitor::inspect_json(&config,include_updates!=0))
    }));
    let out=match result {Ok(Ok(s))=>s,_=>r#"{"error":"Не удалось получить состояние сервера."}"#.into()};
    env.new_string(out).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_drive(
    mut env: JNIEnv,
    _: JObject,
    config: JString,
    request: JString,
    root: JString,
) -> jstring {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let config: String = env.get_string(&config).map_err(|_| ())?.into();
        let request: String = env.get_string(&request).map_err(|_| ())?.into();
        let root: String = env.get_string(&root).map_err(|_| ())?.into();
        Ok::<_, ()>(secret_tunnel_core::drive::execute(&config, &request, &root))
    }));
    let out = match result {
        Ok(Ok(s)) => s,
        _ => r#"{"error":"Не удалось выполнить файловую операцию."}"#.into(),
    };
    env.new_string(out)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_driveProgress(
    env: JNIEnv,
    _: JObject,
    cancel: jni::sys::jboolean,
) -> jstring {
    if cancel != 0 {
        secret_tunnel_core::drive::cancel();
    }
    env.new_string(secret_tunnel_core::drive::progress())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_terminalOpen(mut env:JNIEnv,_:JObject,config:JString,request:JString)->jstring {
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
  let config:String=env.get_string(&config).map_err(|_|())?.into();
  let request:String=env.get_string(&request).map_err(|_|())?.into();
  Ok::<_,()>(secret_tunnel_core::terminal::open_json(&config,&request))
 }));
 let out=match result{Ok(Ok(s))=>s,_=>r#"{"error":"Терминал недоступен."}"#.into()};
 env.new_string(out).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_terminalAction(mut env:JNIEnv,_:JObject,request:JString)->jstring {
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
  let request:String=env.get_string(&request).map_err(|_|())?.into();
  Ok::<_,()>(secret_tunnel_core::terminal::action_json(&request))
 }));
 let out=match result{Ok(Ok(s))=>s,_=>r#"{"error":"Терминал недоступен."}"#.into()};
 env.new_string(out).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}
