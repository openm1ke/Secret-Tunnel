#[cfg(windows)]
fn main() {
    if !secret_tunnel_windows_guard::qa::run_cli(
        std::env::args().skip(1).collect(),
        include_str!(env!("ST_GUARD_MANIFEST_PATH")),
    ) {
        std::process::exit(2);
    }
}
#[cfg(not(windows))]
fn main() {}
