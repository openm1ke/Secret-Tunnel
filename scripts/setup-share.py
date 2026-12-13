#!/usr/bin/env python3
"""Secret Share deployment. Read-only inspection runs as the SSH user.

The desktop verifies the release signature before sending an archive. sudo runs
this bundled script, never code from an SSH user's files. Report only fixed
status codes to the GUI. No URL fragments, objects or keys enter this channel.
"""
import errno
import fcntl
import grp
import gzip
import hashlib
import http.client
import io
import ipaddress
import json
import os
import pathlib
import platform
import pwd
import re
import secrets
import shutil
import socket
import ssl
import stat
import subprocess
import sys
import tarfile
import tempfile
import time

Path = pathlib.Path
ROOT = Path("/opt/secret-tunnel-share")
CONFIG = Path("/etc/st-share")
STATE = CONFIG / "installation.json"
STORE = Path("/var/lib/st-share-store")
CERT = Path("/var/lib/st-share-cert")
WEB = Path("/var/www/html")
CHALLENGE = WEB / ".well-known/acme-challenge"
UNITS = Path("/etc/systemd/system")
IPC = "st-share-ipc"
STORE_USER, WEB_USER, CERT_USER = "st-share-store", "st-share-web", "st-share-cert"
WEB_UNIT, STORE_UNIT = "st-share-web.service", "st-share-store.service"
CERT_UNIT, TIMER = "st-share-cert.service", "st-share-cert.timer"
SUITE = (WEB_UNIT, STORE_UNIT, CERT_UNIT, TIMER)
ACTIVE = (STORE_UNIT, WEB_UNIT, TIMER)
ASSETS = ("index.html", "logo.svg", "styles.css", "viewer.js", "receive.js", "licenses.txt")
BIN = "secret-tunnel-share"
MAX_ARCHIVE = 32 * 1024 * 1024
PREFIX = b"# Managed by Secret Tunnel Share v1\n"


class Refusal(Exception):
    pass


def require(condition, reason="conflict"):
    if not condition:
        raise Refusal(reason)


def run(*cmd, timeout=12, **kwargs):
    return subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, timeout=timeout, **kwargs)


def ctl(*args, timeout=20):
    require(run("systemctl", *args, timeout=timeout).returncode == 0, "systemd")


def exists(path):
    return os.path.lexists(path)


def trusted(path, directory=False):
    st = path.lstat()
    correct_kind = stat.S_ISDIR if directory else stat.S_ISREG
    require(correct_kind(st.st_mode) and st.st_uid == 0 and not st.st_mode & 0o022)


def atomic(path, content, mode=0o644):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        name = Path(tmp.name)
        try:
            tmp.write(content)
            tmp.flush()
            os.fchmod(tmp.fileno(), mode)
            os.fsync(tmp.fileno())
            name.replace(path)
        finally:
            name.unlink(missing_ok=True)


def save(path, value):
    atomic(path, json.dumps(value, separators=(",", ":"), sort_keys=True).encode())


def local_ip(ip):
    # Only the literal destination from the selected profile, never a redirect,
    # hostname, or a target chosen by the remote response.
    addr = ipaddress.IPv4Address(ip)
    require(str(addr) == ip and addr.is_global and not addr.is_multicast and not addr.is_reserved, "ip")
    addresses = json.loads(run("ip", "-j", "-4", "address", "show").stdout)
    require(any(a.get("local") == ip for device in addresses for a in device.get("addr_info", [])), "ip")


def listening(port):
    for table in (Path("/proc/net/tcp"), Path("/proc/net/tcp6")):
        if table.exists():
            for line in table.read_text().splitlines()[1:]:
                cols = line.split()
                if cols[3] == "0A" and int(cols[1].split(":")[1], 16) == port:
                    return True
    return False


def port_free(ip):
    with socket.socket() as test:
        try:
            test.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            test.bind((ip, 8443))
        except OSError:
            raise Refusal("port") from None


def choose_challenge(ip):
    port_free(ip)
    if not listening(80):
        return False
    for folder in (WEB.parent, WEB):
        require(exists(folder), "webroot")
        trusted(folder, True)
    if exists(CHALLENGE.parent):
        trusted(CHALLENGE.parent, True)
    require(not exists(CHALLENGE), "webroot")
    return True


def inspect(ip, uid):
    require(platform.system() == "Linux" and platform.machine() == "x86_64"
            and sys.version_info >= (3, 10) and Path("/run/systemd/system").is_dir()
            and all(shutil.which(x) for x in ("systemctl", "ip", "useradd", "usermod", "groupadd", "gpasswd")), "platform")
    require(uid != 0, "owner")
    local_ip(ip)
    for path in (Path("/opt"), Path("/etc"), Path("/var"), Path("/var/lib"), Path("/etc/systemd"), UNITS):
        trusted(path, True)
    if exists(CONFIG):
        trusted(CONFIG, True)
        require(exists(STATE))
        trusted(STATE)
        state = json.loads(STATE.read_text())
        require(state.get("schema") == 1 and state["owner"] == uid and state["ip"] == ip, "owner")
        require(state["owner_name"] == pwd.getpwuid(uid).pw_name, "owner")
        trusted(ROOT, True)
        for key, name in (("storage", STORE_USER), ("viewer", WEB_USER), ("issuer", CERT_USER)):
            require(pwd.getpwnam(name).pw_uid == state[key])
        require(grp.getgrnam(IPC).gr_gid == state["ipc"])
        for name in SUITE:
            if exists(UNITS / name):
                trusted(UNITS / name)
                require((UNITS / name).read_bytes().startswith(PREFIX))
        if exists(ROOT / "current"):
            require((ROOT / "current").is_symlink() and (ROOT / "current").lstat().st_uid == 0)
        if state["phase"] == "removed":
            state["webroot"] = choose_challenge(ip)
        return state
    for path in (ROOT, STORE, CERT, Path("/run/st-share"), *(UNITS / name for name in SUITE)):
        require(not exists(path))
    for name in (WEB_USER, STORE_USER, CERT_USER, IPC):
        for lookup in (pwd.getpwnam, grp.getgrnam):
            try:
                lookup(name)
            except KeyError:
                continue
            raise Refusal("conflict")
    for unit in SUITE:
        require(run("systemctl", "show", unit, "--property=LoadState", "--value").stdout.strip() == b"not-found")
    webroot = choose_challenge(ip)
    return {"schema": 1, "ip": ip, "owner": uid, "owner_name": pwd.getpwuid(uid).pw_name,
            "instance": "", "webroot": webroot, "version": "", "phase": "available"}


def read_package(stream, digest):
    data = stream.read(MAX_ARCHIVE + 1)
    require(len(data) <= MAX_ARCHIVE and hashlib.sha256(data).hexdigest() == digest, "integrity")
    try:
        with gzip.GzipFile(fileobj=io.BytesIO(data)) as archive:
            tar = archive.read(2 * MAX_ARCHIVE + 1)
        require(len(tar) <= 2 * MAX_ARCHIVE, "archive")
        files = {}
        wanted = {"share/" + BIN, *("share/dist/" + item for item in ASSETS)}
        with tarfile.open(fileobj=io.BytesIO(tar), mode="r:") as archive:
            for index, item in enumerate(archive):
                require(index < 64, "archive")
                name = item.name.removeprefix("./")
                if name not in wanted:
                    continue
                require(item.isreg() and not item.issparse() and name not in files, "archive")
                limit = MAX_ARCHIVE if name == "share/" + BIN else 4 * 1024 * 1024
                require(0 < item.size <= limit, "archive")
                files[name] = archive.extractfile(item).read()
        require(files.keys() == wanted, "missing")
        header = files["share/" + BIN]
        require(header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\x3e\x00", "archive")
        return files
    except (OSError, EOFError, tarfile.TarError, ValueError):
        raise Refusal("archive") from None


def create_roles(state):
    # Never run the public listener, renewal job, or storage worker as root.
    require(run("groupadd", "--system", IPC).returncode == 0)
    state["ipc"] = grp.getgrnam(IPC).gr_gid
    for key, name, home in (("storage", STORE_USER, STORE), ("viewer", WEB_USER, "/nonexistent"),
                            ("issuer", CERT_USER, CERT)):
        require(run("useradd", "--system", "--user-group", "--no-create-home", "--home-dir", str(home),
                    "--shell", "/usr/sbin/nologin", name).returncode == 0)
        state[key] = pwd.getpwnam(name).pw_uid
    state["instance"] = secrets.token_hex(16)
    state["phase"] = "stopped"
    for folder in (ROOT, CONFIG, STORE):
        folder.mkdir()
        folder.chmod(0o755)
    save(STATE, state)


def tree(root, parts):
    for name in parts.split("/"):
        root /= name
        if not exists(root):
            root.mkdir()
            root.chmod(0o755)
        trusted(root, True)
    return root


def prepare(state):
    bridge = tree(CONFIG, "bridge/.config/secret-tunnel")
    save(bridge / "share.json", dict(worker_uid=state["storage"], socket_dir="/run/st-share"))
    trusted(STORE, True)
    config = tree(STORE, ".config/secret-tunnel")
    save(config / "share-worker.json", dict(
        owner_uid=state["owner"], viewer_uid=state["viewer"], socket_dir="/run/st-share",
        max_file_bytes=16 * 1024 * 1024, max_ttl_seconds=7 * 86400,
        upload=dict(bytes=256 * 1024 * 1024, objects=32)))
    storage = tree(STORE, ".local/share/secret-tunnel") / "share-v1"
    if not exists(storage):
        storage.mkdir(mode=0o700)
        os.chown(storage, state["storage"], -1)
    st = storage.lstat()
    require(stat.S_ISDIR(st.st_mode) and st.st_uid == state["storage"] and not st.st_mode & 0o077)
    web_gid = pwd.getpwnam(WEB_USER).pw_gid
    # The issuer's parent stays root-owned. Only the issuer may write account
    # credentials. The web group can traverse to live/ and read the TLS bundle.
    if not exists(CERT):
        CERT.mkdir()
        os.chown(CERT, 0, web_gid)
        CERT.chmod(0o710)
    trusted(CERT, True)
    for subdir, group, mode in (("private", pwd.getpwnam(CERT_USER).pw_gid, 0o700),
                               ("live", web_gid, 0o2750)):
        folder = CERT / subdir
        if not exists(folder):
            folder.mkdir()
            os.chown(folder, state["issuer"], group)
            folder.chmod(mode)
        st = folder.lstat()
        require(stat.S_ISDIR(st.st_mode) and st.st_uid == state["issuer"]
                and st.st_gid == group and stat.S_IMODE(st.st_mode) == mode)
    save(CONFIG / "https.json", dict(ip=state["ip"], worker_uid=state["storage"],
                                    webroot=state["webroot"], instance=state["instance"]))
    if state["webroot"]:
        for folder in (WEB.parent, WEB):
            trusted(folder, True)
        tree(WEB, ".well-known")
        group = pwd.getpwnam(CERT_USER).pw_gid
        if not exists(CHALLENGE):
            CHALLENGE.mkdir()
            os.chown(CHALLENGE, 0, group)
            CHALLENGE.chmod(0o775)
        st = CHALLENGE.lstat()
        require(stat.S_ISDIR(st.st_mode) and st.st_uid == 0 and st.st_gid == group
                and stat.S_IMODE(st.st_mode) == 0o775, "webroot")
        probe_webroot(state)
    else:
        require(not listening(80), "challenge")


def probe_webroot(state):
    token = secrets.token_hex(24)
    proof = CHALLENGE / token
    data = secrets.token_hex(24).encode()
    client = http.client.HTTPConnection(state["ip"], 80, timeout=4)
    with proof.open("xb") as fp:
        fp.write(data)
        os.fchmod(fp.fileno(), 0o644)
    try:
        client.request("GET", "/.well-known/acme-challenge/" + token)
        result = client.getresponse()
        require(result.status == 200 and result.read(len(data) + 1) == data, "challenge")
    except (OSError, http.client.HTTPException):
        raise Refusal("challenge") from None
    finally:
        client.close()
        proof.unlink(missing_ok=True)


def service(role, arg, settings, dependencies="", once=False):
    mode = "Type=oneshot\nTimeoutStartSec=170" if once else "Restart=on-failure\nRestartSec=5"
    text = f"""[Unit]
Description=Secret Tunnel Share ({role})
{dependencies}
[Service]
User={role}
ExecStart={ROOT}/current/{BIN} --share-{arg}-v1
{mode}
UMask=0077
NoNewPrivileges=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectHome=yes
ProtectSystem=strict
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictSUIDSGID=yes
LockPersonality=yes
LimitNOFILE=512
TasksMax=64
MemoryMax=192M
{settings}
"""
    if not once:
        text += "\n[Install]\nWantedBy=multi-user.target\n"
    return PREFIX + text.encode()


def write_units(state):
    store = service(STORE_USER, "worker", f"""Group={IPC}
Environment=HOME={STORE}
RuntimeDirectory=st-share
RuntimeDirectoryMode=0710
ReadWritePaths={STORE}/.local/share/secret-tunnel/share-v1
RestrictAddressFamilies=AF_UNIX
CapabilityBoundingSet=""")
    web = service(WEB_USER, "https", f"""SupplementaryGroups={IPC}
RestrictAddressFamilies=AF_INET AF_UNIX
CapabilityBoundingSet=""", f"After={STORE_UNIT} network-online.target\nWants={STORE_UNIT} network-online.target")
    webroot = state["webroot"]
    rights = f"ReadWritePaths={CHALLENGE}\nCapabilityBoundingSet=" if webroot else (
        "CapabilityBoundingSet=CAP_NET_BIND_SERVICE\nAmbientCapabilities=CAP_NET_BIND_SERVICE")
    cert = service(CERT_USER, "cert", f"""SupplementaryGroups={WEB_USER}
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
ReadWritePaths={CERT}/private {CERT}/live
{rights}""", "After=network-online.target\nWants=network-online.target", True)
    timer = PREFIX + b"""[Unit]
Description=Check the Secret Tunnel Share IP certificate

[Timer]
OnBootSec=10min
OnUnitInactiveSec=12h
RandomizedDelaySec=15min
Unit=st-share-cert.service

[Install]
WantedBy=timers.target
"""
    for name, body in ((STORE_UNIT, store), (WEB_UNIT, web), (CERT_UNIT, cert), (TIMER, timer)):
        atomic(UNITS / name, body)
    ctl("daemon-reload")


def stage(files, version, digest, state):
    name = "release-" + version + "-" + digest[:16]
    dest = ROOT / name
    if not exists(dest):
        with tempfile.TemporaryDirectory(dir=ROOT) as folder:
            stage_dir = Path(folder)
            tree(stage_dir, "dist")
            for path, data in files.items():
                target = stage_dir / path.removeprefix("share/")
                atomic(target, data, 0o755 if target.name == BIN else 0o644)
            stage_dir.chmod(0o755)
            stage_dir.rename(dest)
    trusted(dest, True)
    trusted(dest / "dist", True)
    for path, data in files.items():
        target = dest / path.removeprefix("share/")
        trusted(target)
        require(target.stat().st_size == len(data) and target.read_bytes() == data, "integrity")
    result = run(str(dest / BIN), "--version", user=state["viewer"],
                 group=pwd.getpwnam(WEB_USER).pw_gid, extra_groups=[])
    require(result.returncode == 0 and result.stdout.strip() == ("secret-tunnel-agent " + version).encode(), "version")
    return name


def use(name):
    require(re.fullmatch(r"release-[0-9]+\.[0-9]+\.[0-9]+-[a-f0-9]{16}", name))
    trusted(ROOT / name, True)
    link = ROOT / (".next-" + secrets.token_hex(12))
    link.symlink_to(name)
    link.replace(ROOT / "current")


def stop():
    for name in (TIMER, CERT_UNIT, WEB_UNIT, STORE_UNIT):
        if exists(UNITS / name):
            ctl("stop", name)
    require(not any(run("systemctl", "is-active", "--quiet", name).returncode == 0 for name in SUITE), "systemd")


def revoke_group(state):
    if state["owner_name"] in grp.getgrnam(IPC).gr_mem:
        require(run("gpasswd", "-d", state["owner_name"], IPC).returncode == 0)


def remove(state):
    stop()
    for name in ACTIVE:
        if exists(UNITS / name):
            ctl("disable", name)
    for name in SUITE:
        (UNITS / name).unlink(missing_ok=True)
    ctl("daemon-reload")
    revoke_group(state)
    (ROOT / "current").unlink(missing_ok=True)
    for file in ROOT.iterdir():
        if re.fullmatch(r"release-[0-9]+\.[0-9]+\.[0-9]+-[a-f0-9]{16}", file.name):
            trusted(file, True)
            shutil.rmtree(file)
    # Keep snapshots and private credentials with the reserved UIDs. Otherwise
    # UID reuse could hand a previous installation's data to an unrelated user.
    if state["webroot"] and exists(CHALLENGE):
        try:
            if CHALLENGE.lstat().st_gid == pwd.getpwnam(CERT_USER).pw_gid:
                CHALLENGE.rmdir()
        except OSError as err:
            if err.errno != errno.ENOTEMPTY:
                raise
    state.update(phase="removed", version="", release="")
    save(STATE, state)


def https_ready(state):
    marker = f"STSHARE1 {state['version']} {state['instance']}".encode("ascii")
    client = http.client.HTTPSConnection(state["ip"], 8443, timeout=1.5,
                                         context=ssl.create_default_context())
    try:
        client.request("GET", "/.well-known/secret-tunnel-share")
        res = client.getresponse()
        return res.status == 200 and res.read(len(marker) + 1) == marker
    except (OSError, http.client.HTTPException):
        return False
    finally:
        client.close()


def start(state):
    if state["owner_name"] not in grp.getgrnam(IPC).gr_mem:
        require(run("usermod", "-a", "-G", IPC, state["owner_name"]).returncode == 0, "owner")
    ctl("enable", *ACTIVE)
    ctl("start", STORE_UNIT, WEB_UNIT, TIMER)
    deadline = time.monotonic() + 10
    while True:
        if (all((Path("/run/st-share") / item).is_socket() for item in ("control.sock", "read.sock"))
                and https_ready(state)):
            break
        require(time.monotonic() < deadline, "startup")
        time.sleep(0.2)
    require(all(run("systemctl", "is-active", "--quiet", name).returncode == 0 for name in ACTIVE), "startup")


def deploy(state, files, version, digest):
    require(shutil.disk_usage(ROOT.parent).free >= 96 * 1024 * 1024, "space")
    if state["phase"] == "available":
        create_roles(state)
    previous = state.copy()
    # Stage and validate before touching a running installation. Keep one
    # previous release for rollback. Never change the SSH tunnel's binary.
    if state["version"]:
        require(tuple(map(int, version.split("."))) >= tuple(map(int, state["version"].split("."))), "version")
    name = stage(files, version, digest, state)
    switching = False
    try:
        prepare(state)
        switching = True
        if previous["phase"] == "active":
            stop()
        port_free(state["ip"])
        use(name)
        write_units(state)
        try:
            ctl("start", CERT_UNIT, timeout=175)
        except (Refusal, subprocess.TimeoutExpired):
            raise Refusal("certificate") from None
        state.update(phase="active", release=name, version=version)
        start(state)
        save(STATE, state)
    except Exception:
        try:
            if previous.get("release"):
                if switching:
                    stop()
                    use(previous["release"])
                    write_units(previous)
                    if previous["phase"] == "active":
                        start(previous)
                    save(STATE, previous)
            else:
                remove(state)
        except Exception:
            raise Refusal("rollback") from None
        raise
    keep = {name, previous.get("release")}
    for file in ROOT.iterdir():
        if file.name not in keep and re.fullmatch(r"release-[0-9]+\.[0-9]+\.[0-9]+-[a-f0-9]{16}", file.name):
            trusted(file, True)
            shutil.rmtree(file)


def report(state, admin):
    return {key: state[key] for key in ("phase", "instance", "version", "webroot")} | {"admin": admin}


def main(mode, ip, version, digest, expected):
    os.umask(0o077)
    os.environ["PATH"] = "/usr/sbin:/usr/bin:/sbin:/bin"
    require(re.fullmatch(r"[0-9]{1,8}\.[0-9]{1,8}\.[0-9]{1,8}", version), "version")
    if mode == "inspect":
        state = inspect(ip, os.geteuid())
        admin = shutil.which("sudo") is not None and run("sudo", "-n", "/usr/bin/true").returncode == 0
        return report(state, admin)
    require(mode in ("install", "remove") and os.geteuid() == 0 and "SUDO_UID" in os.environ, "sudo")
    uid = int(os.environ["SUDO_UID"])
    lock = os.open("/run/st-share-deploy.lock", os.O_CREAT | os.O_WRONLY | os.O_NOFOLLOW, 0o600)
    try:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Refusal("busy") from None
        state = inspect(ip, uid)
        require(expected == "{}-{}-{}".format(state["instance"], state["version"], int(state["webroot"])), "changed")
        if mode == "remove":
            require(state["phase"] != "available", "missing")
            remove(state)
        else:
            files = read_package(sys.stdin.buffer, digest)
            deploy(state, files, version, digest)
        return report(state, True)
    finally:
        os.close(lock)


if __name__ == "__main__":
    try:
        result = main(*sys.argv[1:])
    except Refusal as e:
        result = {"error": str(e)}
    except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError):
        result = {"error": "failed"}
    print(json.dumps(result, separators=(",", ":")))
