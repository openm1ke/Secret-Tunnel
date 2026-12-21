"""Optional Linux adapter for an already accepted, dedicated SSH socket.

Run via python3 -I with StandardInput=socket. No listener, proxy, shell,
credentials, configuration changes or automatic installation.
"""

import contextlib
import pwd
import socket
import struct
import subprocess as sp
import sys
from pathlib import Path

PACING = getattr(socket, "SO_MAX_PACING_RATE", 47)
CAP = 600_000


def ceiling(conn):
    value = conn.getsockopt(socket.SOL_SOCKET, PACING, 8)
    if len(value) != 8:
        raise OSError("unsupported pacing option")
    return struct.unpack("=Q", value)[0]


def restore_after_exit(conn, original):
    # A crashed observer cannot lift its own temporary ceiling. Do not
    # overwrite a different policy imposed by the administrator meanwhile.
    if original > CAP and ceiling(conn) == CAP:
        conn.setsockopt(socket.SOL_SOCKET, PACING, struct.pack("=Q", original))


def serve(conn, account, agent, ssh_args, sample=None):
    """Run the system SSH service on its original socket, even without pacing."""
    if account.pw_uid == 0 or account.pw_gid == 0:
        raise ValueError("the pacing observer requires an unprivileged account")
    observer = None
    try:
        try:
            original = ceiling(conn)
            observer = sp.Popen(
                [str(agent), "--pace-ssh-socket"],
                stdin=conn,
                stdout=sp.DEVNULL,
                stderr=sp.DEVNULL,
                user=account.pw_uid,
                group=account.pw_gid,
                extra_groups=[],
                env={"PATH": "/usr/bin:/bin"},
                cwd="/",
            )
        except OSError:
            print("SSH pacing unavailable", file=sys.stderr)
        with sp.Popen(
            ["/usr/sbin/sshd", "-i", *ssh_args], stdin=conn, stdout=conn
        ) as child:
            while child.poll() is None:
                if observer is not None and observer.poll() is not None:
                    try:
                        restore_after_exit(conn, original)
                    except OSError:
                        print("Cannot restore SSH pacing limit", file=sys.stderr)
                    else:
                        observer = None
                if sample is not None:
                    sample(conn, observer)
                elif observer is None:
                    conn.close()
                    return child.wait()
                with contextlib.suppress(sp.TimeoutExpired):
                    child.wait(timeout=0.05 if sample else 1)
            return child.returncode
    finally:
        if observer is not None:
            observer.terminate()
            try:
                observer.wait(timeout=1)
            except sp.TimeoutExpired:
                observer.kill()
                observer.wait()


if __name__ == "__main__":
    if len(sys.argv) != 1 or not sys.flags.isolated:
        raise SystemExit("use isolated Python with no arguments")
    with socket.socket(fileno=0) as accepted:
        if (
            accepted.family not in (socket.AF_INET, socket.AF_INET6)
            or accepted.type != socket.SOCK_STREAM
        ):
            raise SystemExit("expected connected TCP socket on stdin")
        accepted.getpeername()
        raise SystemExit(
            serve(
                accepted,
                pwd.getpwnam("st-pacing"),
                Path("/usr/local/libexec/secret-tunnel/secret-tunnel-agent"),
                ["-e", "-f", "/etc/ssh/sshd_config_secret_tunnel"],
            )
        )
