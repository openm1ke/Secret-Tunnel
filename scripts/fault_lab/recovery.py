"""Run each case in new PID/network namespaces in the disposable Lima lab."""

import argparse
import contextlib
import hashlib
import json
import os
import signal
import socket
import struct
import subprocess as sp
import sys
import threading
import time
from pathlib import Path

if __package__:
    from .performance import MODES
    from .run import exact
    from .soak import PROFILES
else:
    from performance import MODES
    from run import exact
    from soak import PROFILES

CASES = (
    "baseline",
    "healthy",
    "ssh_reset",
    "entry",
    "jump",
    "exit",
    "kill",
    "hang",
    "silent",
    "blackhole_backup",
    "bad_backup",
    "bad_stall_backup",
    "stop_preflight",
    "both_unavailable",
    "both_down",
    "downlink",
    "readdress",
    "pause20",
    "dns",
    "socks",
    "rtt",
    "jitter",
    "loss",
    "brief",
    "long",
    "backup",
    "worker_crash",
    "stop_backoff",
    "stop_connect",
)
LOCAL = "127.0.0.1"
PORT = 32100


def call(*args):
    sp.run(args, check=True, stdout=sp.DEVNULL)


def destination(label):
    import select

    with (
        socket.socket(socket.AF_INET6) as tcp6,
        socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as udp6,
        socket.socket() as tcp,
        socket.socket(type=2) as udp,
        socket.socket(type=2) as dns,
    ):
        for s in (tcp, udp, dns):
            s.bind((LOCAL, 53 if s == dns else 32010))
        tcp6.bind(("::1", 32010))
        udp6.bind(("::1", 32010))
        tcp6.listen()
        tcp.listen()
        print("ready", flush=True)
        while True:
            for s in select.select([tcp, udp, dns, tcp6, udp6], [], [])[0]:
                if s in (tcp, tcp6):
                    with s.accept()[0] as c:
                        c.settimeout(1)
                        with contextlib.suppress(OSError, EOFError):
                            c.sendall(label + exact(c, 12))
                else:
                    data, peer = s.recvfrom(1024)
                    if s == dns:
                        # One A answer. Each namespace has a different result.
                        reply = (
                            data[:2] + bytes.fromhex("81800001000100000000") + data[12:]
                        )
                        reply += bytes.fromhex("c00c00010001000000010004c00002") + label
                    else:
                        reply = label + data
                    s.sendto(reply, peer)


def probe(kind):
    tcp = kind in ("tcp", "tcp6")
    addr = (
        b"\x01"
        + socket.inet_aton(LOCAL)
        + (53 if kind == "dns" else 32010).to_bytes(2, "big")
    )
    if kind.endswith("6"):
        addr = bytes([4]) + socket.inet_pton(socket.AF_INET6, "::1") + addr[-2:]
    token = os.urandom(12)
    with socket.create_connection((LOCAL, PORT), timeout=0.4) as c:
        c.sendall(bytes.fromhex("050100"))
        if exact(c, 2) != b"\x05\x00":
            return None
        c.sendall(
            b"\x05\x01\x00" + addr if tcp else bytes.fromhex("05030001000000000000")
        )
        response = exact(c, 10)
        if response[:4] != bytes.fromhex("05000001"):
            return None
        if tcp:
            c.sendall(token)
            data = exact(c, 13)
            return data[0] if data[1:] == token else None
        with socket.socket(type=socket.SOCK_DGRAM) as d:
            d.settimeout(0.4)
            d.connect((LOCAL, int.from_bytes(response[-2:], "big")))
            frame = bytes(3) + addr
            if kind == "dns":
                token = (
                    token[:2]
                    + bytes.fromhex("01000001000000000000")
                    + b"\x18"
                    + token.hex().encode()
                    + b"\x07invalid\0\0\x01\0\x01"
                )
            d.send(frame + token)
            data = d.recv(1024)
            if not data.startswith(frame):
                return None
            body = data[len(frame) :]
            if kind == "dns":
                expected = (
                    token[:2] + bytes.fromhex("81800001000100000000") + token[12:]
                )
                expected += bytes.fromhex("c00c00010001000000010004c00002")
                return body[-1] if body[:-1] == expected else None
            return body[0] if body[1:] == token else None


class Monitor:
    """Only packet counts on client loopback. Exit loopbacks live in separate namespaces."""

    def __init__(self):
        self.valid = True
        self.sniffer = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.htons(3))
        # SO_RCVBUFFORCE is confined to this guest socket. Nested SSH bursts
        # can overflow the default Linux queue between sequential probes.
        self.sniffer.setsockopt(socket.SOL_SOCKET, 33, 4 * 1024 * 1024)
        self.sniffer.bind(("lo", 0))
        self.sniffer.setblocking(False)
        self.receiver = socket.socket(type=socket.SOCK_DGRAM)
        self.receiver.bind((LOCAL, 32011))
        self.receiver.settimeout(0.2)
        self.sender = socket.socket(type=socket.SOCK_DGRAM)
        self.tx6 = socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)
        self.rx6 = socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)
        self.rx6.bind(("::1", 32011))
        self.rx6.settimeout(0.2)

    def calibrate(self, emit):
        # Exercise the same destination filter outside the observed interval.
        for port in (32010, 53):
            self.sender.sendto(os.urandom(16), (LOCAL, port))
            self.tx6.sendto(os.urandom(16), ("::1", port))
        self.sample(emit, "calibration")

    def sample(self, emit, event="control"):
        token = os.urandom(16)
        self.sender.sendto(token, (LOCAL, 32011))
        self.tx6.sendto(token, ("::1", 32011))
        try:
            direct = self.receiver.recv(100) == token and self.rx6.recv(100) == token
        except OSError:
            direct = False
        hits = control = hits6 = control6 = 0
        while True:
            try:
                packet = self.sniffer.recv(96)
            except BlockingIOError:
                break
            if packet[12:14] == bytes.fromhex("86dd") and packet[20] in (6, 17):
                port = int.from_bytes(packet[56:58], "big")
                hits6 += port in (32010, 53)
                control6 += port == 32011 and packet.endswith(token)
            if packet[12:14] != b"\x08\x00" or packet[23] not in (6, 17):
                continue
            offset = 16 + 4 * (packet[14] & 15)
            port = int.from_bytes(packet[offset : offset + 2], "big")
            hits += port in (32010, 53)
            control += port == 32011 and packet.endswith(token)
        drops = int.from_bytes(self.sniffer.getsockopt(263, 6, 8)[4:], sys.byteorder)
        expected = 4 if event == "calibration" else 0
        self.valid &= bool(
            direct and control and control6 and drops == 0 and hits == hits6 == expected
        )
        emit(
            event,
            direct=direct,
            observed=control,
            hits=hits,
            drops=drops,
            hits6=hits6,
            observed6=control6,
        )


def sockets(proc):
    for f in (proc / "fd").iterdir():
        with contextlib.suppress(FileNotFoundError):
            yield os.readlink(f).startswith("socket:")


def resources(pid):
    proc = Path("/proc") / str(pid)
    stat = (proc / "stat").read_text().split()
    return {
        "cpu_ticks": int(stat[13]) + int(stat[14]),
        "hz": os.sysconf("SC_CLK_TCK"),
        "rss_kib": int(stat[23]) * os.sysconf("SC_PAGE_SIZE") // 1024,
        "sockets": sum(sockets(proc)),
        "threads": int(stat[19]),
        "fds": len(list((proc / "fd").iterdir())),
        "processes": len(list(Path("/proc").glob("[0-9]*"))),
    }


def agent_pid():
    for path in Path("/proc").glob("[0-9]*/cmdline"):
        with contextlib.suppress(OSError):
            args = path.read_bytes().split(b"\0")
            if args[0].endswith(b"/secret-tunnel-agent") and any(
                a.startswith(b"--stdio-v3") for a in args
            ):
                return int(path.parent.name)
    raise RuntimeError("no scoped agent")


def paced_until(info, prev, until, now):
    """Match the client thresholds on a guest-owned sender socket."""
    if len(info) < 224:
        return prev, 0

    def field(i):
        return struct.unpack_from("=I", info, i)[0]

    reorder = field(220)
    if not field(148) or field(68) < max(12000, 8 * field(148)):
        until = 0
    elif reorder > prev and field(80) * field(16) <= 32768:
        until = now + 10
    return reorder, until


def serve_one(addr, port, policy, args):
    # Only the one lab SSH session. No system-wide tuning or live sshd changes.
    if (
        addr != "192.0.2.2"
        or port != "32103"
        or os.stat("/proc/self/ns/net").st_ino == os.stat("/proc/1/ns/net").st_ino
    ):
        raise RuntimeError("private exit namespace required")
    with socket.socket() as listener:
        listener.bind((addr, int(port)))
        listener.listen()
        conn, _ = listener.accept()
    if policy in ("agent", "crash"):
        import pwd

        from ssh_socket import CAP, ceiling, serve

        account = pwd.getpwnam(
            next(arg.split("=", 1)[1] for arg in args if arg.startswith("AllowUsers="))
        )
        agent = Path(account.pw_dir) / ".local/bin/secret-tunnel-agent"

        def sample(sock, observer):
            rate = ceiling(sock)
            if (
                policy == "crash"
                and rate == CAP
                and observer is not None
                and Path("restored").exists()
            ):
                observer.kill()
            # One file in the per-case directory, no addresses or payloads.
            temp = Path("sender.tmp")
            temp.write_text(
                json.dumps(
                    {
                        "rate": rate,
                        "observer": observer is not None and observer.poll() is None,
                    }
                )
            )
            temp.replace("sender.json")

        with conn:
            serve(conn, account, agent, args, sample)
        return
    with (
        conn,
        sp.Popen(["/usr/sbin/sshd", "-i", *args], stdin=conn, stdout=conn) as child,
    ):
        prev = 0
        limited = 0
        pacing = getattr(socket, "SO_MAX_PACING_RATE", 47)
        original = struct.unpack("=Q", conn.getsockopt(socket.SOL_SOCKET, pacing, 8))[0]
        current = original
        while child.poll() is None:
            info = conn.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 256)
            if info[0] != 1:
                break
            if policy == "paced":
                now = time.monotonic()
                prev, limited = paced_until(info, prev, limited, now)
                rate = min(original, 600000) if now < limited else original
                if current != rate:
                    conn.setsockopt(socket.SOL_SOCKET, pacing, struct.pack("=Q", rate))
                    current = rate
            time.sleep(0.03)
        conn.close()


def setup(user, case):
    import pwd

    uid = pwd.getpwnam(user).pw_uid
    run = ["runuser", "-u", user, "--"]
    call("ip", "link", "set", "lo", "up")
    env = dict(os.environ, ST_LAB_KEY=str(Path.cwd() / "identity"), ST_LAB_USER=user)
    output = sp.check_output(
        [
            *run,
            "./worker",
            "lab::fixture_keys",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ],
        text=True,
    )
    for line in output.splitlines():
        if "STKEY " in line:
            key, pin = line.split("STKEY ", 1)[1].split()
            env["ST_LAB_" + key] = pin
    if not all(
        "ST_LAB_" + key in env
        for key in ("identity", "ENTRY", "JUMP", "PRIMARY", "BACKUP")
    ):
        raise RuntimeError("worker did not generate the isolated fixture")
    namespaces = {}
    for i, prefix in enumerate(("192.0.2", "198.51.100"), 1):
        holder = sp.Popen(
            ["unshare", "-n", "sh", "-c", "echo ready; exec sleep 265000"],
            stdout=sp.PIPE,
        )
        if holder.stdout.readline() != b"ready\n":
            raise RuntimeError("namespace failed")
        ns = ["nsenter", "-t", str(holder.pid), "-n"]
        namespaces[i] = ns
        link = "path" + str(i)
        call(
            "ip",
            "link",
            "add",
            link,
            "type",
            "veth",
            "peer",
            "name",
            "peer",
            "netns",
            str(holder.pid),
        )
        for cmd, dev, suffix in [([], link, ".1/30"), (ns, "peer", ".2/30")]:
            call(*cmd, "ip", "addr", "add", prefix + suffix, "dev", dev)
            call(*cmd, "ip", "link", "set", dev, "up")
        call(*ns, "ip", "link", "set", "lo", "up")
        server = sp.Popen(
            [*ns, sys.executable, "-B", "recovery.py", "--echo", str(i)], stdout=sp.PIPE
        )
        if server.stdout.readline() != b"ready\n":
            raise RuntimeError("echo failed")
    servers = {}
    for name, addr, port, ns in [
        ("ENTRY", LOCAL, 32101, []),
        ("JUMP", LOCAL, 32102, []),
        ("PRIMARY", "192.0.2.2", 32103, namespaces[1]),
        ("BACKUP", "198.51.100.2", 32103, namespaces[2]),
    ]:
        command = ["/usr/sbin/sshd", "-D"]
        if name == "PRIMARY" and case.startswith("core-downlink-inet"):
            command = [
                sys.executable,
                "-B",
                "recovery.py",
                "--inet",
                addr,
                str(port),
                "crash"
                if "-crash-" in case
                else "agent"
                if "-agent" in case
                else "paced"
                if "paced" in case
                else "none",
            ]
        servers[name] = sp.Popen(
            [
                *ns,
                *command,
                "-e",
                "-h",
                str(Path.cwd() / name),
                "-p",
                str(port),
                "-o",
                "ListenAddress=" + addr,
                "-o",
                "AllowUsers=" + user,
                "-o",
                "AuthorizedKeysFile=" + str(Path.cwd() / "identity.pub"),
                "-o",
                "PasswordAuthentication=no",
                "-o",
                "AuthenticationMethods=publickey",
                "-o",
                "PidFile=" + str(Path.cwd() / (name + ".pid")),
            ],
            stderr=sp.DEVNULL,
        )
    time.sleep(0.15)
    if any(p.poll() is not None for p in servers.values()):
        raise RuntimeError("sshd failed")
    return env, namespaces, uid


def inject(case, ns):
    if case in ("kill", "hang"):
        pid = agent_pid()
        os.kill(pid, signal.SIGKILL if case == "kill" else signal.SIGSTOP)
        return
    if case in ("jitter", "loss", "rtt"):
        args = {"jitter": "delay 50ms 25ms", "loss": "loss 3%", "rtt": "delay 80ms"}
        call(
            "tc",
            "qdisc",
            "replace",
            "dev",
            "path1",
            "root",
            "netem",
            *args[case].split(),
        )
        return
    if case == "readdress":
        call("ip", "link", "set", "path1", "down")
        call("ip", "addr", "del", "192.0.2.1/30", "dev", "path1")
        call(*ns[1], "ip", "route", "add", "192.0.2.5/32", "dev", "peer")
        return
    if case == "downlink":
        call(
            *ns[1],
            "iptables",
            "-A",
            "OUTPUT",
            "-p",
            "tcp",
            "--sport",
            "32103",
            "-j",
            "DROP",
        )
        return
    if case in ("baseline", "healthy"):
        return
    port = {"entry": 32101, "jump": 32102, "socks": PORT, "dns": 53}.get(case, 32103)
    command = ns[1] if case == "dns" else []
    action = (
        ["REJECT", "--reject-with", "tcp-reset"]
        if case in ("ssh_reset", "entry", "jump", "exit", "backup", "socks")
        else ["DROP"]
    )
    spec = ["-p", "udp" if case == "dns" else "tcp", "--dport", str(port)]
    if port == 32103:
        spec.extend(["-d", "192.0.2.2"])
    call(*command, "iptables", "-A", "OUTPUT", *spec, "-j", *action)


def experiment(case, user, policy="current", duration="0"):
    if os.getpid() != 1 or socket.if_nameindex() != [(1, "lo")]:
        raise RuntimeError("requires private PID and network namespaces")
    epoch = time.monotonic_ns()

    def now():
        return (time.monotonic_ns() - epoch) // 1000

    lock = threading.Lock()

    def emit(event, **fields):
        with lock:
            row = dict(case=case, us=now(), event=event, **fields)
            print(json.dumps(row), flush=True)

    env, ns, uid = setup(user, case)
    env["ST_LAB_CASE"] = (
        "backup" if case in ("stop_preflight", "both_unavailable", "both_down") else case
    )
    env["ST_LAB_POLICY"] = policy
    if case == "bad_stall_backup":
        env["ST_LAB_CASE"] = "blackhole_backup"
    if case in ("bad_backup", "bad_stall_backup"):
        env["ST_LAB_BACKUP"] = env["ST_LAB_PRIMARY"]
    if case in MODES:
        import performance

        performance.run(case, env, ns, uid, emit, sys.modules[__name__], int(duration))
        return
    client = sp.Popen(
        [
            "./worker",
            "lab::recovery_worker",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ],
        user=uid,
        extra_groups=[],
        group=uid,
        env=env,
        stdin=sp.PIPE,
        stdout=sp.PIPE,
        stderr=sp.STDOUT,
    )
    ready = threading.Event()
    retry = threading.Event()
    reconnect = threading.Event()
    reserve_failed = threading.Event()

    preflight = threading.Event()
    terminal = threading.Event()
    rejected = threading.Event()

    def read():
        on_reserve = False
        for line in client.stdout:
            if b"STMETRIC " in line:
                emit("sample", **json.loads(line.split(b"STMETRIC ", 1)[1]))
            if b"STLAB " in line:
                stamp, event = line.split(b"STLAB ", 1)[1].split()
                emit(event.decode(), core_us=int(stamp))
                if event in (b"attempt_primary", b"attempt_backup"):
                    on_reserve = event == b"attempt_backup"
                if on_reserve and event == b"retry_scheduled":
                    reserve_failed.set()
                if event == b"preflight_start":
                    preflight.set()
                if event == b"terminal":
                    terminal.set()
                if event in (b"detected_HostKeyRejected", b"preflight_key_rejected"):
                    rejected.set()
                if event == b"socks_ready":
                    ready.set()
                if event == b"retry_scheduled":
                    retry.set()
                if event == b"attempt_primary" and retry.is_set():
                    reconnect.set()

    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    if not ready.wait(15):
        raise RuntimeError("startup failed")
    monitor = Monitor()
    monitor.calibrate(emit)
    monitor.sample(emit)
    kinds = ("tcp", "udp", "dns")
    if case in (
        "entry",
        "jump",
        "exit",
        "dns",
        "backup",
        "blackhole_backup",
        "bad_backup",
        "bad_stall_backup",
        "stop_preflight",
        "both_unavailable",
        "both_down",
        "stop_connect",
        "stop_backoff",
        "worker_crash",
    ):
        kinds += ("tcp6", "udp6")
    for kind in kinds:
        value = probe(kind)
        emit("before_" + kind, exit=value)
        if value != 1:
            raise RuntimeError("unexpected exit")
    monitor.sample(emit)
    emit("resources_before", **resources(client.pid))
    if case == "soak":
        import soak

        ok = soak.run(int(duration), client, monitor, emit, sys.modules[__name__])
        emit("stop")
        client.stdin.close()
        if client.wait(timeout=8) != 0:
            raise RuntimeError("worker failed")
        reader.join(1)
        release(emit, monitor)
        emit("finished", delivery=ok)
        if not ok:
            raise SystemExit(2)
        return
    delay = {
        "hang": 0,  # SIGSTOP persists until namespace teardown
        "blackhole_backup": 100,
        "downlink": 24,
        "pause20": 20,
        "silent": 76,
        "long": 90,
        "brief": 2,
        "readdress": 2,
        "dns": 2,
        "socks": 2,
        "backup": 5,
        "baseline": 0,
        "healthy": 35,
        "kill": 0,
        "jitter": 3,
        "rtt": 3,
        "loss": 5,
    }.get(case, 0.6)

    # Continue exercising the direct control path while a backup handshake
    # or cancellation is outstanding, even if the worker has no listener.
    def wait_exit(seconds):
        deadline = time.monotonic() + seconds
        while True:
            monitor.sample(emit)
            try:
                return client.wait(
                    timeout=min(0.1, max(0, deadline - time.monotonic()))
                )
            except sp.TimeoutExpired:
                if time.monotonic() >= deadline:
                    raise

    def wait_stage(stage):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            monitor.sample(emit)
            if stage.wait(0.1):
                return True
        return stage.is_set()

    emit("fault", policy=policy, load1=os.getloadavg()[0])
    if case in ("bad_backup", "bad_stall_backup"):
        if case == "bad_stall_backup":
            inject("blackhole_backup", ns)
            # Keep demanding data while the primary is silent. The wrong
            # reserve key must stop recovery before a new listener appears.
            deadline = time.monotonic() + 95
            while client.poll() is None and time.monotonic() < deadline:
                for kind in kinds:
                    try:
                        value = probe(kind)
                    except (OSError, EOFError):
                        value = None
                    emit("probe", kind=kind, exit=value)
                    monitor.sample(emit)
                    if value == 2:
                        raise RuntimeError("unverified reserve delivered data")
                time.sleep(0.15)
        else:
            inject("backup", ns)
        if wait_exit(12) != 0:
            raise RuntimeError("owner failed")
        reader.join(1)
        if not (terminal.is_set() and rejected.is_set()):
            raise RuntimeError("no terminal rejection")
        for kind in kinds:
            if kind == "tcp6":
                monitor.sample(emit)
            try:
                value = probe(kind)
            except (OSError, EOFError):
                value = None
            emit("probe", kind=kind, exit=value)
            monitor.sample(emit)
            if value is not None:
                raise RuntimeError("data after rejected key")
        release(emit, monitor)
        emit("finished", shutdown=True)
        return
    if case in ("stop_preflight", "both_unavailable"):
        # Stall the reserve handshake until cancellation or a preflight denial.
        call(
            "iptables",
            "-A",
            "OUTPUT",
            "-o",
            "path2",
            "-p",
            "tcp",
            "--dport",
            "32103",
            "-j",
            "DROP",
        )
        inject("backup", ns)
        if not wait_stage(preflight):
            raise RuntimeError("no preflight")
        if case == "stop_preflight":
            emit("stop")
            client.stdin.close()
        if wait_exit(8) != 0:
            raise RuntimeError("worker failed")
        if case == "both_unavailable" and not terminal.wait(1):
            raise RuntimeError("reserve denial missing")
    elif case == "both_down":
        # Block the reserve first. Only restore it after a failed attempt
        # under the shipping policy, keeping the primary down until teardown.
        reserve_rule = ("OUTPUT", "-o", "path2", "-p", "tcp", "--dport", "32103",
                        "-j", "REJECT", "--reject-with", "tcp-reset")
        call("iptables", "-A", *reserve_rule)
        inject("backup", ns)
        emit("both_blocked")
    elif case == "worker_crash":
        client.kill()
        if wait_exit(5) != -signal.SIGKILL:
            raise RuntimeError("kill failed")
        emit("worker_exited")
    elif case in ("stop_backoff", "stop_connect"):
        inject("kill", ns)
        if not wait_stage(retry):
            raise RuntimeError("missing retry")
        if case == "stop_connect":
            inject("silent", ns)
            if not wait_stage(reconnect):
                raise RuntimeError("missing attempt")
            time.sleep(0.15)
        emit("stop")
        client.stdin.close()
        if wait_exit(8) != 0:
            raise RuntimeError("stop failed")
    else:
        inject(case, ns)
    if case in (
        "worker_crash",
        "stop_backoff",
        "stop_connect",
        "stop_preflight",
        "both_unavailable",
    ):
        reader.join(1)
        for kind in kinds:
            if kind == "tcp6":
                monitor.sample(emit)
            try:
                value = probe(kind)
            except (OSError, EOFError):
                value = None
            emit("probe", kind=kind, exit=value)
            if value is not None:
                raise RuntimeError("unexpected data after shutdown")
        monitor.sample(emit)
        release(emit, monitor)
        emit("finished", shutdown=True)
        return
    start = now()
    restored = False
    succeeded = set()
    target = 2 if case in ("backup", "blackhole_backup", "both_down") else 1
    while (
        now() - start
        < (max(delay, 80 if case in ("hang", "readdress") else 0) + 48) * 1e6
    ):
        if not restored and case == "both_down":
            if reserve_failed.is_set():
                call("iptables", "-D", *reserve_rule)
                emit("restored")
                restored = True
        elif not restored and now() - start >= delay * 1e6:
            call("iptables", "-F", "OUTPUT")
            call(*ns[1], "iptables", "-F", "OUTPUT")
            if case in ("jitter", "rtt", "loss"):
                call("tc", "qdisc", "del", "dev", "path1", "root")
            if case == "readdress":
                call("ip", "addr", "add", "192.0.2.5/29", "dev", "path1")
                call("ip", "link", "set", "path1", "up")
            emit("restored")
            if case == "readdress" and policy == "signal":
                client.stdin.write(b"address_changed\n" * 10)
                client.stdin.flush()
                emit("change_burst", count=10)
            restored = True
        succeeded.clear()
        for kind in kinds:
            if kind == "tcp6":
                monitor.sample(emit)
            try:
                value = probe(kind)
            except (OSError, EOFError):
                value = None
            emit("probe", kind=kind, exit=value)
            if case == "both_down" and not restored and value is not None:
                raise RuntimeError("delivery with both routes disabled")
            if (restored or case == "blackhole_backup") and value == target:
                succeeded.add(kind)
        monitor.sample(emit)
        if len(succeeded) == len(kinds):
            break
        time.sleep(0.15)
    emit("resources_after", **resources(client.pid))
    emit("stop")
    client.stdin.close()
    if client.wait(timeout=8) != 0:
        raise RuntimeError("worker failed")
    reader.join(1)
    release(emit, monitor)
    emit("finished", delivery=len(succeeded) == len(kinds))
    if len(succeeded) != len(kinds):
        raise SystemExit(2)


def release(emit, monitor):
    with socket.socket() as bind:
        bind.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        bind.bind((LOCAL, PORT))
    emit("released")
    monitor.sample(emit)
    monitor.calibrate(emit)
    if not monitor.valid:
        raise RuntimeError("packet control failed or unexpected direct traffic")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--policy",
        choices=("current", "candidate", "signal", "preflight"),
        default="current",
    )
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--soak", choices=PROFILES)
    group.add_argument("--bench", nargs="+", choices=MODES)
    parser.add_argument(
        "--trials",
        type=int,
        default=0,
        help="warm single-stream repetitions per benchmark",
    )
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    group.add_argument("--cases", nargs="+", choices=CASES)
    parser.add_argument("--repeat", type=int, default=1)
    args = parser.parse_args()
    if args.soak:
        args.cases = ["soak"]
    if args.bench:
        args.cases = args.bench
    if not 0 <= args.trials <= 1000 or (args.trials and not args.bench):
        parser.error("trials require --bench and 0..1000")
    if args.cases is None:
        args.cases = [
            case for case in CASES
            if (case not in ("stop_preflight", "both_unavailable") or args.policy == "preflight")
            and (case != "both_down" or args.policy == "current")
        ]
    if "both_down" in args.cases and args.policy != "current":
        parser.error("both_down requires --policy current")
    if args.policy != "preflight" and set(args.cases).intersection(
        ("stop_preflight", "both_unavailable")
    ):
        parser.error("stop_preflight and both_unavailable require --policy preflight")
    seconds = PROFILES.get(args.soak, args.trials)
    from vm import context, remote, shell

    home = Path(os.environ["LIMA_HOME"]).resolve()
    if home == Path.home() / ".lima" or args.repeat < 1:
        parser.error("isolated guest and positive repeat required")
    context()
    digest = json.loads((home / "lab.json").read_text())["digest"]
    if shell("sha256sum", ".local/bin/secret-tunnel-agent").split()[0] != digest:
        raise RuntimeError("guest agent changed")
    failed = False
    args.out.mkdir(parents=True, exist_ok=False)
    folder = shell("mktemp", "-d", ".st-a3.XXXXXXXXXX")
    if not folder.startswith(".st-a3.") or not folder[7:].isalnum():
        raise ValueError("unexpected guest folder")
    try:
        hashes = {}
        for file, name in [
            (args.binary, "worker"),
            (Path(__file__).parents[1] / "ssh_socket.py", "ssh_socket.py"),
            (Path(__file__), "recovery.py"),
            (Path(__file__).with_name("run.py"), "run.py"),
            (Path(__file__).with_name("soak.py"), "soak.py"),
            (Path(__file__).with_name("performance.py"), "performance.py"),
        ]:
            data = file.read_bytes()
            hashes[name] = hashlib.sha256(data).hexdigest()
            sp.run(
                remote(
                    "sh",
                    "-ec",
                    f"cat > {folder}/{name}; chmod 700 {folder}/{name}",
                    pipe=True,
                ),
                input=data,
                check=True,
                cwd="/",
            )
        for i, case in enumerate(list(args.cases) * args.repeat):
            print(i, case, flush=True)
            with (args.out / f"{i:03}-{case}.jsonl").open("x") as stream:
                row = {
                    "case": case,
                    "event": "manifest",
                    "policy": args.policy,
                    "trials": args.trials,
                    "soak": args.soak,
                    "runner_sha256": {k: v for k, v in hashes.items() if k != "worker"},
                    "agent_sha256": digest,
                    "sha256": hashes["worker"],
                }
                print(json.dumps(row), file=stream, flush=True)
                shell("mkdir", folder + "/" + str(i))
                try:
                    result = sp.run(
                        remote(
                            "sh",
                            "-ec",
                            f"cd {folder}/{i}; ln -s ../worker; ln -s ../ssh_socket.py; ln -s ../recovery.py; ln -s ../run.py; ln -s ../soak.py; ln -s ../performance.py; exec sudo unshare -npf --mount-proc --kill-child python3 -B recovery.py --guest {case} $(id -un) {args.policy} {seconds}",
                        ),
                        stdout=stream,
                        check=False,
                        timeout=195 + (seconds * 35 if args.bench else seconds),
                        cwd="/",
                    )
                    code = result.returncode
                except sp.TimeoutExpired:
                    code = 124
                if code:
                    failed = True
                    print(
                        json.dumps(
                            {"case": case, "event": "harness_error", "code": code}
                        ),
                        file=stream,
                    )
                    print("harness error", flush=True)
    finally:
        shell("rm", "-rf", "--", folder)
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--echo"]:
        destination(bytes([int(sys.argv[2])]))
    elif sys.argv[1:2] == ["--inet"]:
        serve_one(*sys.argv[2:5], sys.argv[5:])
    elif sys.argv[1:2] == ["--guest"]:
        experiment(*sys.argv[2:])
    else:
        main()
