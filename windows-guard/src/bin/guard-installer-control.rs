#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod control {
    use secret_tunnel_windows_guard as guard;
    use std::{
        mem::{size_of, zeroed},
        os::windows::ffi::OsStrExt,
        ptr::null_mut,
        sync::mpsc,
        time::Duration,
    };
    use windows_sys::Win32::{
        Foundation::*,
        Security::*,
        System::{Com::*, Threading::*},
        UI::Shell::*,
    };

    fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain(Some(0)).collect()
    }
    fn elevated() -> Result<bool, String> {
        unsafe {
            let mut token = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(format!("Cannot query installer token: {}", GetLastError()));
            }
            let mut info: TOKEN_ELEVATION = zeroed();
            let mut length = 0;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                (&mut info as *mut TOKEN_ELEVATION).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut length,
            );
            let error = GetLastError();
            CloseHandle(token);
            if ok == 0 {
                Err(format!("Cannot query installer elevation: {error}"))
            } else {
                Ok(info.TokenIsElevated != 0)
            }
        }
    }
    fn run_elevated(command: &str) -> Result<u32, String> {
        let exe = wide(std::env::current_exe().map_err(|e| e.to_string())?);
        let verb = wide("runas");
        let parameters = wide(format!("{command} --elevated"));
        unsafe {
            let _ = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
            let mut info: SHELLEXECUTEINFOW = zeroed();
            info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
            info.lpVerb = verb.as_ptr();
            info.lpFile = exe.as_ptr();
            info.lpParameters = parameters.as_ptr();
            if ShellExecuteExW(&mut info) == 0 {
                return Err(format!(
                    "Guard installer elevation was not confirmed: {}",
                    GetLastError()
                ));
            }
            if info.hProcess.is_null() {
                return Err("No elevated guard installer process".into());
            }
            let wait = WaitForSingleObject(info.hProcess, 35_000);
            let mut code = 2;
            let ok = wait == WAIT_OBJECT_0 && GetExitCodeProcess(info.hProcess, &mut code) != 0;
            CloseHandle(info.hProcess);
            if ok {
                Ok(code)
            } else {
                Err("Guard installer did not finish within its deadline".into())
            }
        }
    }
    fn run(command: &str, already_relaunched: bool) -> Result<u32, String> {
        if !guard::installer_needs_admin()? {
            return Ok(0);
        }
        if !elevated()? {
            if already_relaunched {
                return Err(
                    "Administrator privileges are required for installed guard state".into(),
                );
            }
            return run_elevated(command);
        }
        match command {
            "check-update" => guard::prepare_app_update()?,
            "uninstall" => guard::uninstall()?,
            _ => unreachable!(),
        }
        Ok(0)
    }
    pub fn main() {
        let args: Vec<_> = std::env::args().skip(1).collect();
        // A destructive QA harness must reject the production helper before
        // issuing any uninstall. The namespace is never chosen by an argument.
        #[cfg(feature = "qa")]
        if args.len() == 1 && args[0] == "check-qa-scope" {
            std::process::exit(0);
        }
        if args.is_empty()
            || !matches!(args[0].as_str(), "check-update" | "uninstall")
            || args.len() > 2
            || (args.len() == 2 && args[1] != "--elevated")
        {
            std::process::exit(2);
        }
        let relaunched = args.len() == 2;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = tx.send(run(&args[0], relaunched));
        });
        // Even a frozen SCM dispatcher must not leave the installer waiting
        // forever. Failure keeps the application files available for recovery.
        let result = rx
            .recv_timeout(Duration::from_secs(if relaunched { 30 } else { 45 }))
            .map_err(|_| "Guard installer timed out; application files must be retained".to_owned())
            .and_then(|result| result);
        match result {
            Ok(code) => std::process::exit(code as i32),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        }
    }
}

#[cfg(windows)]
fn main() {
    control::main();
}
#[cfg(not(windows))]
fn main() {
    std::process::exit(2);
}
