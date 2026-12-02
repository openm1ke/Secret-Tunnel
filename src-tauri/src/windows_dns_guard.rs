//! A parent-owned, temporary filter behind the redirector, never a DNS proxy.
//! Packets already redirected to a local relay no longer have destination 53.
use std::path::Path;

pub const COMPONENT_MARKER: &str = "windows-system-dns-v1";
// The pinned ProxyBridge opens NETWORK at +123. This handle sees its bypasses
// and remains open if the CLI exits. Do not exclude injected/impostor packets.
pub const FILTER: &std::ffi::CStr = match std::ffi::CStr::from_bytes_with_nul(
    concat!(include_str!("windows_dns_filter.txt"), "\0").as_bytes(),
) {
    Ok(filter) => filter,
    Err(_) => panic!("static DNS filter contains no NUL"),
};
pub const PRIORITY: i16 = -1000;

pub struct DnsGuard {
    #[cfg(windows)]
    _native: Option<native::Guard>,
    #[cfg(test)]
    observer: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}

impl DnsGuard {
    pub fn open(directory: &Path) -> Result<Self, String> {
        #[cfg(windows)]
        return Ok(Self {
            _native: Some(native::Guard::open(directory)?),
            #[cfg(test)]
            observer: None,
        });
        #[cfg(not(windows))]
        {
            let _ = directory;
            Err("Защита системного DNS доступна только в Windows".into())
        }
    }

    #[cfg(test)]
    pub fn for_test(observer: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Self {
        Self {
            #[cfg(windows)]
            _native: None,
            observer: Some(observer),
        }
    }
}

impl Drop for DnsGuard {
    fn drop(&mut self) {
        #[cfg(test)]
        if let Some(observer) = &self.observer {
            observer.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

#[cfg(windows)]
mod native {
    use super::{FILTER, PRIORITY};
    use std::{
        ffi::{c_char, c_void},
        os::windows::ffi::OsStrExt,
        path::Path,
    };

    type Handle = *mut c_void;
    type Open = unsafe extern "C" fn(*const c_char, i32, i16, u64) -> Handle;
    type Close = unsafe extern "C" fn(Handle) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
        fn GetProcAddress(module: Handle, name: *const c_char) -> *mut c_void;
        fn FreeLibrary(module: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    pub struct Guard {
        library: Handle,
        handle: Handle,
        close: Close,
    }

    // WinDivert handles can be closed from another thread. This owner is moved
    // under RedirectState's mutex; its library outlives the close function.
    unsafe impl Send for Guard {}

    impl Guard {
        pub fn open(directory: &Path) -> Result<Self, String> {
            let mut path: Vec<u16> = directory
                .join("WinDivert.dll")
                .as_os_str()
                .encode_wide()
                .collect();
            if path.contains(&0) {
                return Err("Некорректный путь WinDivert.dll".into());
            }
            path.push(0);
            unsafe {
                // Resolve dependencies only next to the reviewed DLL or in System32.
                let library = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800);
                if library.is_null() {
                    return Err(format!(
                        "Не удалось загрузить защиту DNS (Win32 {})",
                        GetLastError()
                    ));
                }
                let open = GetProcAddress(library, c"WinDivertOpen".as_ptr());
                let close = GetProcAddress(library, c"WinDivertClose".as_ptr());
                if open.is_null() || close.is_null() {
                    FreeLibrary(library);
                    return Err("В WinDivert.dll отсутствует API защиты DNS".into());
                }
                let open: Open = std::mem::transmute(open);
                let close: Close = std::mem::transmute(close);
                // NETWORK=0, DROP=0x0002: no userspace receive loop or packet queue.
                let handle = open(FILTER.as_ptr(), 0, PRIORITY, 0x0002);
                if handle.is_null() || handle as isize == -1 {
                    let error = GetLastError();
                    FreeLibrary(library);
                    return Err(format!("Не удалось включить защиту DNS (Win32 {error}). Нужны права администратора и рабочий WinDivert."));
                }
                Ok(Self {
                    library,
                    handle,
                    close,
                })
            }
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                (self.close)(self.handle);
                FreeLibrary(self.library);
            }
        }
    }
}
