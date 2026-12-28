//! Only coarse, user-visible hardware. Never send hostnames, volume names,
//! addresses, serial numbers, free space or persistent platform identifiers.
#[cfg(target_vendor = "apple")]
fn apple(name: &std::ffi::CStr) -> Vec<u8> {
    let mut bytes = [0u8; 256];
    let mut n = bytes.len();
    // Read-only, fixed sysctl names and a caller-owned bounded result buffer.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut n,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || n > bytes.len() {
        return vec![];
    }
    bytes[..n].to_vec()
}
#[cfg(unix)]
fn volume(path: &std::ffi::CStr) -> Option<u64> {
    let mut stats = std::mem::MaybeUninit::uninit();
    // Only use the struct when the OS initialized it.
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return None;
    }
    let v = unsafe { stats.assume_init() };
    (v.f_blocks as u64).checked_mul(v.f_frsize as u64)
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || " ._()-·/+".contains(*c))
        .take(80)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(super) fn summary() -> String {
    #[cfg(target_vendor = "apple")]
    let (model, ram, disk) = {
        let machine = if cfg!(target_os = "ios") {
            c"hw.machine"
        } else {
            c"hw.model"
        };
        let model = String::from_utf8_lossy(&apple(machine))
            .trim_end_matches('\0')
            .replace(',', ".");
        let chip = String::from_utf8_lossy(&apple(c"machdep.cpu.brand_string"))
            .trim_end_matches('\0')
            .to_owned();
        let platform = if cfg!(target_os = "ios") {
            "iOS"
        } else {
            "macOS"
        };
        (
            format!("{platform} {model} {chip}"),
            apple(c"hw.memsize").try_into().ok().map(u64::from_ne_bytes),
            volume(c"/"),
        )
    };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let (model, ram, disk) = {
        #[cfg(target_os = "android")]
        let (model, path) = {
            let prop = |key: &str| {
                std::process::Command::new("/system/bin/getprop")
                    .arg(key)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| clean(&String::from_utf8_lossy(&o.stdout)))
                    .unwrap_or_default()
            };
            (
                format!(
                    "Android {} {} {}",
                    prop("ro.build.version.release"),
                    prop("ro.product.manufacturer"),
                    prop("ro.product.model")
                ),
                c"/data",
            )
        };
        #[cfg(target_os = "linux")]
        let (model, path) = (format!("Linux {}", std::env::consts::ARCH), c"/");
        let ram = std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("MemTotal:"))?
                .split_whitespace()
                .nth(1)?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        });
        (model, ram, volume(path))
    };
    #[cfg(windows)]
    let (model, ram, disk) = {
        let mut status = windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX::default();
        status.dwLength = std::mem::size_of_val(&status) as u32;
        let ok = unsafe {
            windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut status)
        } != 0;
        (
            format!("Windows {}", std::env::consts::ARCH),
            ok.then_some(status.ullTotalPhys),
            None::<u64>,
        )
    };
    #[cfg(not(any(
        target_vendor = "apple",
        windows,
        target_os = "linux",
        target_os = "android"
    )))]
    let (model, ram, disk) = (std::env::consts::OS.to_owned(), None::<u64>, None::<u64>);
    let mut out = clean(&model);
    while out.len() > 100 {
        out.pop();
    }
    if let Some(n) = ram.filter(|n| *n > 0) {
        out.push_str(&format!(" · RAM {} GiB", n.div_ceil(1 << 30)));
    }
    if let Some(n) = disk.filter(|n| *n > 0) {
        out.push_str(&format!(" · FS {} GB", n / 1_000_000_000));
    }
    out
}
