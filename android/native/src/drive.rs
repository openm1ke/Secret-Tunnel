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

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_driveControl(
    mut env: JNIEnv, _: JObject, root: JString, request: JString,
) -> jstring {
    let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let root:String=env.get_string(&root).map_err(|_|())?.into();
        let request:String=env.get_string(&request).map_err(|_|())?.into();
        Ok::<_,()>(secret_tunnel_core::drive::recovery::control(&root,&request))
    }));
    let out=match result {Ok(Ok(s))=>s,_=>r#"{"error":"Drive recovery unavailable"}"#.into()};
    env.new_string(out).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_driveTransfer(
    mut env: JNIEnv, _: JObject, config: JString, root: JString, generation:jni::sys::jlong,
) -> jstring {
    let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let config:String=env.get_string(&config).map_err(|_|())?.into();
        let root:String=env.get_string(&root).map_err(|_|())?.into();
        let generation=u64::try_from(generation).map_err(|_|())?;
        Ok::<_,()>(secret_tunnel_core::drive::recovery::transfer(&config,&root,generation))
    }));
    let out=match result {Ok(Ok(s))=>s,_=>r#"{"error":"Drive recovery unavailable"}"#.into()};
    env.new_string(out).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_driveApi(
    mut env: JNIEnv, _: JObject, config:JString, root:JString, request:JString,
)->jstring {
    let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
        let config:String=env.get_string(&config).map_err(|_|())?.into();
        let root:String=env.get_string(&root).map_err(|_|())?.into();
        let request:String=env.get_string(&request).map_err(|_|())?.into();
        Ok::<_,()>(secret_tunnel_core::drive::api::dispatch(&config,&root,&request))
    }));
    let out=match result{Ok(Ok(s))=>s,_=>secret_tunnel_core::drive::api::response(Err(secret_tunnel_core::drive::api::ErrorCode::Internal.into()))};
    env.new_string(out).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_driveObserve(mut env:JNIEnv,_:JObject,root:JString,callback:JObject)->jni::sys::jlong {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
        let root:String=env.get_string(&root).ok()?.into();
        let vm=env.get_java_vm().ok()?;let callback=env.new_global_ref(callback).ok()?;
        secret_tunnel_core::drive::events::start(std::path::Path::new(&root),move |snapshot|{
            let Ok(raw)=serde_json::to_string(&snapshot) else{return false;};
            let Ok(mut env)=vm.attach_current_thread() else{return false;};
            let Ok(value)=env.new_string(raw) else{return false;};
            let ok=env.call_method(callback.as_obj(),"onDriveSnapshot","(Ljava/lang/String;)V",&[jni::objects::JValue::Object(&value)]).is_ok();
            if !ok{let _=env.exception_clear();}ok
        }).ok().and_then(|id|i64::try_from(id).ok())
    })).ok().flatten().unwrap_or(0)
}
#[no_mangle]
pub extern "system" fn Java_dev_secrettunnel_android_NativeBridge_driveUnobserve(_:JNIEnv,_:JObject,handle:jni::sys::jlong){
    if let Ok(id)=u64::try_from(handle){secret_tunnel_core::drive::events::stop(id);}
}
