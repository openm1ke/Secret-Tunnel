#!/usr/bin/env python3
"""Bootstrap private file storage for the SSH user. Never invoke sudo or open a port."""
import fcntl
import json
import os
import pathlib
import pwd
import stat
import struct
import subprocess
import sys
import tempfile
import time

HOME = pathlib.Path(os.environ["HOME"])
AGENT = HOME / ".local/bin/secret-tunnel-agent"
CONFIG = HOME / ".config/secret-tunnel"
DATA = HOME / ".local/share/secret-tunnel"
UNIT = "secret-tunnel-download.service"
UNIT_FILE = HOME / ".config/systemd/user" / UNIT
SERVICE = b"""# Managed by Secret Tunnel
[Unit]
Description=Secret Tunnel HTTPS downloads

[Service]
ExecStart=%h/.local/bin/secret-tunnel-agent --download-worker-v1
Restart=on-failure
RestartSec=10
UMask=0077
NoNewPrivileges=yes
PrivateTmp=yes

[Install]
WantedBy=default.target
"""
DRIVE = b'{"bytes":1073741824,"objects":128}\n'
DOWNLOAD = b'{"staging_bytes":268435456,"jobs":16}\n'


class WritableDirectory(ValueError):
    """Only coarse public location codes may leave the server."""


def safe(path, directory=False):
    st = path.lstat()
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    if directory and kind(st.st_mode) and st.st_mode & 0o022:
        if path == HOME:
            raise WritableDirectory("writable_home")
        if path in (HOME / ".config", CONFIG):
            raise WritableDirectory("writable_config")
        if path == HOME / ".local" or HOME / ".local" in path.parents:
            raise WritableDirectory("writable_local")
    if not kind(st.st_mode) or st.st_uid not in (0, os.geteuid()) or st.st_mode & 0o022:
        raise ValueError("unsafe path")


def directory(path, create=True):
    if not HOME.is_absolute() or HOME == HOME.parent:
        raise ValueError("unsafe home")
    safe(HOME, True)
    current = HOME
    for part in path.relative_to(HOME).parts:
        current /= part
        if create:
            current.mkdir(mode=0o700, exist_ok=True)
        elif not os.path.lexists(current):
            return
        safe(current, True)


def ensure(path, data):
    # Publish a complete file without following symlinks or replacing concurrent edits.
    created = False
    if not os.path.lexists(path):
        with tempfile.NamedTemporaryFile(dir=path.parent) as tmp:
            tmp.write(data)
            tmp.flush()
            os.fsync(tmp.fileno())
            try:
                os.link(tmp.name, path)
                created = True
            except FileExistsError:
                pass
    safe(path)
    return created


def run(*cmd, data=b"", timeout=4):
    return subprocess.run(cmd, input=data, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          check=True, timeout=timeout).stdout


def check_drive():
    payload = b'{"op":"info"}'
    framed = struct.pack(">I", len(payload)) + payload
    reply = run(str(AGENT), "--file-stdio-v1", data=framed)
    if len(reply) < 4 or len(reply) - 4 != struct.unpack(">I", reply[:4])[0]:
        raise ValueError("frame")
    msg = json.loads(reply[4:])
    if msg["result"] != "info":
        raise ValueError("protocol")
    data = msg["data"]
    if (isinstance(data, dict) and data.get("version") == 1 and data.get("max_chunk") == 1048576
            and all(data.get(k) is True for k in ("drive", "catalog", "folders", "recycle"))):
        return data


def set_capacity(automatic, expected):
    directory(CONFIG, create=False)
    directory(AGENT.parent, create=False)
    safe(AGENT)
    directory(DATA / "files-v1", create=False)
    fd = os.open(CONFIG, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        if os.path.lexists(CONFIG / "files.disabled"):
            return False
        policy = CONFIG / "file-store.json"
        marker = CONFIG / "file-store-auto.json"
        for path in (policy, marker):
            if path == marker and not os.path.lexists(path):
                continue
            safe(path)
            st = path.lstat()
            if st.st_uid != os.geteuid() or st.st_size > 4096 or json.loads(path.read_bytes()) != expected:
                return False
        if not (check_drive() or {}).get("capacity"):
            return False
        if automatic:
            ensure(marker, json.dumps(expected).encode())
        elif os.path.lexists(marker):
            marker.unlink()
        os.fsync(fd)
        return check_drive()["capacity"]["adaptive"] is automatic
    finally:
        os.close(fd)


def worker():
    reply = run(str(AGENT), "--download-stdio-v1", data=b'{"op":"snapshot"}')
    return json.loads(reply)["ok"]["worker_running"] is True


def unit_property(name):
    return run("systemctl", "--user", "show", UNIT, "--property=" + name, "--value").strip()


def current_worker():
    pid = int(unit_property("MainPID"))
    return pid > 0 and os.path.samefile("/proc/%d/exe" % pid, AGENT)


def start_worker(*args):
    try:
        run("systemctl", "--user", *args, UNIT, timeout=8)
    except subprocess.CalledProcessError:
        if unit_property("Result") != b"start-limit-hit":
            raise
        # A burst of upgrades and rollbacks can exhaust the same systemd
        # budget as a crash loop. Respect the limit, then try one start.
        time.sleep(10.25)
        run("systemctl", "--user", "start", UNIT, timeout=8)


def manage(running, stop=False):
    # A test HOME or a manually managed service must not affect the login account.
    if HOME != pathlib.Path(pwd.getpwuid(os.geteuid()).pw_dir):
        return "external"
    # SSH exec does not always inherit the environment that PAM supplies to
    # interactive shells. Use only this UID's private systemd user bus.
    runtime = pathlib.Path("/run/user") / str(os.geteuid())
    if not (runtime / "bus").is_socket():
        return "external"
    safe(runtime, True)
    if runtime.stat().st_uid != os.geteuid() or (runtime / "bus").lstat().st_uid != os.geteuid():
        raise ValueError("unsafe user bus")
    os.environ["XDG_RUNTIME_DIR"] = str(runtime)
    os.environ["DBUS_SESSION_BUS_ADDRESS"] = "unix:path=" + str(runtime / "bus")
    directory(UNIT_FILE.parent, create=False)
    if not os.path.lexists(UNIT_FILE):
        if running or stop:
            return "external"
        # Do not shadow a system-wide user unit.
        if unit_property("LoadState") != b"not-found":
            return "external"
        directory(UNIT_FILE.parent)
        ensure(UNIT_FILE, SERVICE)
    safe(UNIT_FILE)
    if UNIT_FILE.stat().st_size != len(SERVICE) or UNIT_FILE.read_bytes() != SERVICE:
        return "external"
    if unit_property("LoadState") == b"not-found" or unit_property("NeedDaemonReload") == b"yes":
        run("systemctl", "--user", "daemon-reload")
    # A user override may redirect ExecStart to a different worker.
    if unit_property("FragmentPath") != os.fsencode(UNIT_FILE) or unit_property("DropInPaths"):
        return "external"
    if stop:
        run("systemctl", "--user", "disable", "--now", UNIT, timeout=8)
        return "stopped"
    if running:
        if not int(unit_property("MainPID")):
            return "external"
        if not current_worker():
            start_worker("restart")
    else:
        start_worker("enable", "--now")
    return "managed"


def reconcile(status):
    # A worker may release the queue lock between the initial snapshot and
    # systemd's response. Re-read both after a transient process or bus error.
    for attempt in range(2):
        try:
            managed = manage(status["worker"])
            if managed != "managed":
                if not status["worker"]:
                    status["detail"] = managed
                return
            status["worker"] = False
            end = time.monotonic() + 4
            while time.monotonic() < end:
                if worker() and current_worker():
                    status["worker"] = True
                    return
                time.sleep(0.15)
        except (FileNotFoundError, subprocess.CalledProcessError) as err:
            status["worker"] = False
            if isinstance(err, subprocess.CalledProcessError) and unit_property("Result") == b"start-limit-hit":
                raise
            if attempt:
                raise
        if not attempt:
            time.sleep(0.25)
            status["worker"] = worker()


def setup(mode):
    status = {"drive": False, "download": False, "worker": False, "detail": "agent"}
    failed = (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError)
    try:
        directory(CONFIG, create=False)
        if os.path.lexists(CONFIG / "files.disabled"):
            status["detail"] = "disabled"
            return status
        directory(AGENT.parent, create=False)
        safe(AGENT)
        caps = run(str(AGENT), "--help")
        if mode == "rollback" and b"--download-worker-v1" not in caps:
            status["detail"] = manage(False, stop=True)
            return status
        if b"--file-stdio-v1" not in caps:
            status["detail"] = "incompatible"
            return status
        status["detail"] = "drive"
        directory(DATA / "files-v1", create=False)
        created = False
        if mode == "setup":
            directory(CONFIG)
            created = ensure(CONFIG / "file-store.json", DRIVE)
        info = check_drive()
        if not info:
            status["detail"] = "incompatible"
            return status
        status["drive"] = True
        if created and info.get("capacity"):
            set_capacity(True, json.loads(DRIVE))
        status["detail"] = "download"
        if b"--download-worker-v1" not in caps:
            status["detail"] = "incompatible"
            return status
        directory(DATA / "downloads-v1", create=False)
        if mode == "setup":
            ensure(CONFIG / "download.json", DOWNLOAD)
        status["worker"] = worker()
        status["download"] = True
        status["detail"] = "worker"
        if mode == "setup" or (mode == "rollback" and status["worker"]):
            reconcile(status)
        if status["worker"]:
            status["detail"] = "ready"
    except WritableDirectory as exc:
        if not status["drive"]:
            status["detail"] = exc.args[0]
    except failed:
        # Never log user policy contents, keys, job URLs or output from the remote binary.
        pass
    return status


if __name__ == "__main__":
    os.umask(0o077)
    if len(sys.argv) == 4 and sys.argv[1] in ("automatic", "fixed"):
        try:
            ok = set_capacity(sys.argv[1] == "automatic", {"bytes": int(sys.argv[2]), "objects": int(sys.argv[3])})
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError):
            ok = False
        print(json.dumps(ok))
        raise SystemExit(0)
    if len(sys.argv) != 2 or sys.argv[1] not in ("setup", "inspect", "rollback"):
        raise SystemExit("usage: setup-file-services.py setup|inspect|rollback")
    print(json.dumps(setup(sys.argv[1]), separators=(",", ":")))
