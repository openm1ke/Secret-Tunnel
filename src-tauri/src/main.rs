#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    if secret_tunnel_lib::run_windows_guard_control() {return;}
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref()==Some("--windows-guard-service") {
        let _=secret_tunnel_lib::run_windows_guard_service();
        return;
    }
    #[cfg(all(windows,feature="windows-guard-test"))]
    if secret_tunnel_lib::run_windows_guard_qa() {return;}
    #[cfg(target_os = "macos")]
    if secret_tunnel_lib::run_redirect_guardian_if_requested() {
        return;
    }
    secret_tunnel_lib::run()
}
