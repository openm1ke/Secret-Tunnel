//! Optional sidecar for one accepted, socket-activated SSH connection.
//! Never read, write, duplicate or shut down the byte stream.
use std::{io, os::fd::AsFd, thread, time::Duration};

pub(super) fn observe() -> io::Result<()> {
    // The supervisor drops privileges before handing us the socket. Do not
    // accidentally run an agent installed in a user's home as a privileged daemon.
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let parent = unsafe { libc::getppid() };
    let input = io::stdin();
    let mut pacing = secret_tunnel_mux::tcp_pacing::Pacing::default();
    while parent > 1 && unsafe { libc::getppid() } == parent && pacing.observe(input.as_fd())? {
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
