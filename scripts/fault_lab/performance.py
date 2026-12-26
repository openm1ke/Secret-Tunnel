"""Isolated guest only. A single binary and echo service for all comparisons."""

import asyncio as aio
import contextlib
import itertools
import json
import os
import platform
import re
import resource
import signal
import socket
import subprocess as sp
import sys
import tempfile
import threading
import time
from pathlib import Path

if __package__:
    from .run import exact
else:
    from run import exact

ACK_TRACE = ("baseline2", "socket2", "baseline3", "socket3", "route3")
LATENCY = (
    *ACK_TRACE,
    "entry2",
    "plain2",
    "exit_ack2",
    "jump_ack2",
    "both_ack2",
    "local_ack2",
)
DIAGNOSTIC = {
    "small3": 32,
    "legacy3": 32,
    "fan3": 32,
    "drain3": 32,
    "pause3": 32,
    "original3": 32,
    "tight3": 1,
    "trace3": 32,
    "wide3": 128,
    "tight2": 1,
    "tight1": 1,
}
MATCHED = {
    f"{transport}-{profile}": profile
    for transport in ("direct", "core")
    for profile in ("fixed", "delay", "ramp")
}
MATCHED.update(
    dict.fromkeys(
        (
            "core-steady",
            "direct-transition",
            "core-fresh",
            "core-min",
            "core-restore",
            "core-downlink",
            "core-downlink-video",
            "core-downlink-auto",
            "core-downlink-auto-video",
            "core-downlink-auto-chain",
            "core-downlink-auto-fixed",
            "core-downlink-auto-restore",
            "core-downlink-inet",
            "core-downlink-inet-agent",
            "core-downlink-inet-agent-fixed",
            "core-downlink-inet-agent-video",
            "core-downlink-inet-agent-restore",
            "core-downlink-inet-agent-crash-restore",
            "core-downlink-inet-paced",
            "core-downlink-inet-paced-video",
            "core-downlink-min",
            "core-downlink-fresh",
            "core-downlink-wan",
            "core-wan",
        ),
        "delay",
    )
)
MATCHED["core-downlink-inet-agent-fixed"] = "fixed"
MATCHED["core-downlink-auto-fixed"] = "fixed"
MODES = (
    *MATCHED,
    *DIAGNOSTIC,
    *LATENCY,
    "direct",
    "core1",
    "core2",
    "core3",
    "reserve",
    "aes",
    "chacha",
    "small_window",
    "fixed",
    "delay",
    "ordered",
    "correlated",
    "upper",
    "lossy",
    "slow",
    "limit",
    "multi",
    "crash",
)
LEVELS = (1, 10, 50, 100, 250, 500, 1000)
SERVER = "192.0.2.2"
PORT = 32012
LOCAL = "127.0.0.1"
ADDRESS = b"\x01" + socket.inet_aton(SERVER) + PORT.to_bytes(2, "big")
CLOCK = time.monotonic_ns


async def serve(download=False):
    async def echo(reader, writer):
        try:
            if download:
                request = await reader.readexactly(36)
                size = int.from_bytes(request[:4], "big")
                if not 0 < size <= 4194304:
                    return
                payload = request[4:] * 2048
                for n in range(0, size, len(payload)):
                    writer.write(payload[: size - n])
                    await writer.drain()
                return
            while data := await reader.read(65536):
                writer.write(data)
                await writer.drain()
        except (OSError, aio.IncompleteReadError):
            pass
        finally:
            writer.close()

    class Datagram(aio.DatagramProtocol):
        def connection_made(self, transport):
            self.sock = transport

        def datagram_received(self, data, addr):
            self.sock.sendto(data, addr)

    await aio.get_running_loop().create_datagram_endpoint(
        Datagram, local_addr=(SERVER, PORT)
    )
    server = await aio.start_server(echo, SERVER, PORT, backlog=2048)
    print("ready", flush=True)
    async with server:
        await server.serve_forever()


def control():
    token = os.urandom(24)
    with socket.socket(type=socket.SOCK_DGRAM) as d:
        d.settimeout(1)
        d.connect((SERVER, PORT))
        d.send(token)
        return d.recv(100) == token


def process(pid, lab):
    path = Path("/proc") / str(pid)
    try:
        counters = {
            k: int(v)
            for k, v in (
                line.split(":") for line in (path / "io").read_text().splitlines()
            )
        }
        return dict(
            lab.resources(pid),
            syscr=counters["syscr"],
            syscw=counters["syscw"],
            read_chars=counters["rchar"],
            write_chars=counters["wchar"],
        )
    except OSError:
        return None


def sender_stats(namespace):
    """Only numeric fields from the dedicated guest exit, never endpoint data."""
    result = sp.run(
        [*namespace, "ss", "-tinH", "state", "established", "sport", "=", ":32103"],
        check=True,
        capture_output=True,
        text=True,
        timeout=1,
    )
    return {
        k: float(v)
        for k, v in re.findall(
            r"\b(cwnd|rtt|minrtt|bytes_acked|bytes_retrans|notsent|reord_seen|delivered):([0-9.]+)",
            result.stdout,
        )
    }


class Owner:
    def __init__(self, mode, env, uid, emit, port, sender=None):
        self.sender = sender
        self.port = port
        self.trace = (
            mode in MATCHED
            or mode in DIAGNOSTIC
            or mode
            in (
                "fixed",
                "delay",
                "ordered",
                "correlated",
                "upper",
                "lossy",
            )
        )
        self.ready = threading.Event()
        self.metrics = {}
        self.starts = 0
        self.emit = emit
        opts = {
            "user": uid,
            "group": uid,
            "extra_groups": [],
            "stdin": sp.PIPE,
            "stdout": sp.PIPE,
            "stderr": sp.STDOUT,
        }
        start = CLOCK()
        local = dict(
            env,
            ST_LAB_CASE="backup" if mode == "reserve" else "performance",
            ST_LAB_PORT=str(port),
            ST_LAB_HOPS=mode[-1]
            if (mode.startswith("core") and mode not in MATCHED)
            or mode in LATENCY
            or mode in DIAGNOSTIC
            else "1",
        )
        if mode == "core-downlink-auto-chain":
            local["ST_LAB_HOPS"] = "3"
        if mode in ("legacy3", "small3"):
            local["ST_LAB_FRAGMENT"] = "1"
        if mode in ("original3", "pause3", "small3", "legacy3", "fan3", "drain3"):
            local["ST_LAB_PAUSE_RX"] = "1"
            local["ST_LAB_ORIGINAL"] = str(
                int(mode in ("original3", "legacy3", "fan3"))
            )
        if mode in LATENCY and mode not in (
            "entry2",
            "socket2",
            "socket3",
            "route3",
        ):
            local["ST_LAB_ACK"] = "off"
        if mode in DIAGNOSTIC:
            local["ST_LAB_DEPTH"] = str(DIAGNOSTIC[mode])
        if mode in ("aes", "chacha"):
            local["ST_LAB_CIPHER"] = mode
        if mode == "small_window":
            local["ST_LAB_WINDOW"] = "65536"
        if mode == "limit":
            local["ST_LAB_LIMIT"] = "64"
        self.proc = sp.Popen(
            [
                "./worker",
                "lab::recovery_worker",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ],
            env=local,
            **opts,
        )
        threading.Thread(target=self.read, daemon=True).start()
        if not self.ready.wait(12):
            raise RuntimeError("owner failed to start")
        emit("owner", port=port, start_ms=(CLOCK() - start) / 1e6)

    def read(self):
        for line in self.proc.stdout:
            if b"STMETRIC " in line:
                self.metrics = json.loads(line.split(b"STMETRIC ", 1)[1])
                if self.sender:
                    try:
                        self.metrics["sender_tcp"] = sender_stats(self.sender)
                    except (OSError, sp.SubprocessError):
                        self.metrics["sender_tcp"] = {}
                    with contextlib.suppress(OSError, ValueError):
                        self.metrics["sender_policy"] = json.loads(
                            Path("sender.json").read_text()
                        )
                if self.trace:
                    self.emit(
                        "progress",
                        port=self.port,
                        generation=self.starts,
                        **self.metrics,
                    )
            if b"STLAB " in line:
                event = line.split()[-1].decode()
                self.emit("worker", stage=event, port=self.port)
                if event == "socks_ready":
                    self.starts += 1
                    self.ready.set()
                if event == "retired":
                    self.ready.clear()

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=10)
        if self.proc.returncode:
            raise RuntimeError("abnormal shutdown")
        with socket.socket() as test:
            test.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            test.bind((LOCAL, self.port))
        self.emit("released", port=self.port)


async def connect(port):
    start = CLOCK()
    async with aio.timeout(12):
        reader, writer = await aio.open_connection(
            LOCAL if port else SERVER, port or PORT
        )
        try:
            if port:
                writer.write(bytes.fromhex("050100"))
                if await reader.readexactly(2) != bytes.fromhex("0500"):
                    raise ValueError("SOCKS negotiation")
                writer.write(bytes.fromhex("050100") + ADDRESS)
                if (await reader.readexactly(10))[:4] != bytes.fromhex("05000001"):
                    raise ValueError("SOCKS rejected")
            return reader, writer, (CLOCK() - start) / 1e6
        except BaseException:
            writer.close()
            raise


async def transfer(pair, size, slow=False, progress=None, download=False):
    reader, writer, _ = pair
    stamp = CLOCK()
    payload = os.urandom(32) * 2048 if download else os.urandom(min(size, 65536))
    async with aio.timeout(20):

        async def send():
            if download:
                writer.write(size.to_bytes(4, "big") + payload[:32])
                await writer.drain()
                return
            for n in range(0, size, len(payload)):
                writer.write(payload[: size - n])
                await writer.drain()

        async def receive():
            if slow:
                await aio.sleep(0.25)
            for n in range(0, size, len(payload)):
                want = payload[: size - n]
                if await reader.readexactly(len(want)) != want:
                    raise ValueError("mismatched payload")
                if progress is not None:
                    now = CLOCK()
                    progress["gap_ms"] = max(
                        progress["gap_ms"], (now - progress["last"]) / 1e6
                    )
                    progress["last"] = now
                    progress["bytes"] += len(want)

        await aio.gather(send(), receive())
    return (CLOCK() - stamp) / 1e6


def set_netem(args, namespace=(), device="path1"):
    sp.run(
        [
            *namespace,
            "tc",
            "qdisc",
            "replace",
            "dev",
            device,
            "root",
            "handle",
            "1:",
            "netem",
            *args.split(),
        ],
        check=True,
    )


async def tcp(ports, count, mode, emit, sample, trial=None):
    # Keep successful connections open until all peers have attempted admission.
    gate = aio.Semaphore(48)

    async def one(i):
        async with gate:
            return await connect(ports[i % len(ports)])

    transition = mode == "direct-transition"
    if transition:
        # Keep the exact TCP sockets across the change, just as SSH does.
        set_netem("delay 1us")
    start = CLOCK()
    result = await aio.gather(*(one(i) for i in range(count)), return_exceptions=True)
    pairs = [p for p in result if isinstance(p, tuple)]
    admission_ms = (CLOCK() - start) / 1e6
    if transition:
        await aio.gather(*(transfer(pair, 65536) for pair in pairs))
        set_netem("delay 30ms 8ms")
    if trial is None:
        await aio.sleep(0.32)
        sample("held", count)
    size = max(4096, 4194304 // count)
    if mode == "slow":
        size = 2097152
    try:
        stamp = CLOCK()
        progress = [{"bytes": 0, "last": stamp, "gap_ms": 0} for _ in pairs]
        times = await aio.gather(
            *(
                transfer(
                    p,
                    size,
                    mode == "slow" and i == 0,
                    progress[i],
                    mode.endswith("-video"),
                )
                for i, p in enumerate(pairs)
            ),
            return_exceptions=True,
        )
        end = CLOCK()
        seconds = (end - stamp) / 1e9
        good = [v for v in times if isinstance(v, float)]
        emit(
            "tcp" if trial is None else "repeat",
            trial=trial,
            count=count,
            accepted=len(pairs),
            verified=len(good),
            received=[v["bytes"] for v in progress],
            max_gap_ms=[
                max(v["gap_ms"], (end - v["last"]) / 1e6 if v["bytes"] < size else 0)
                for v in progress
            ],
            bytes_each=size,
            open_ms=[p[2] for p in pairs],
            admission_ms=admission_ms,
            transfer_ms=good,
            seconds=seconds,
            mbps=len(good) * size * 8 / seconds / 1e6,
            errors=[
                type(e).__name__ for e in result + times if isinstance(e, BaseException)
            ],
        )
        return len(good) == len(pairs) == (min(64, count) if mode == "limit" else count)
    finally:
        for _, w, _ in pairs:
            w.close()
        await aio.gather(
            *(w.wait_closed() for _, w, _ in pairs), return_exceptions=True
        )


def ack_samples(lines):
    """Match loopback sshd responses to cumulative ACKs. Never store payloads."""
    pending = {}
    samples = {"32101": [], "32102": []}
    for line in lines:
        match = re.match(
            r"^(\d+\.\d+) IP 127\.0\.0\.1\.(\d+) > 127\.0\.0\.1\.(\d+): Flags \[.*?\], (?:seq \d+:(\d+), )?ack (\d+),",
            line,
        )
        if not match:
            continue
        stamp, src, dst, end, ack = match.groups()
        us = round(float(stamp) * 1e6)
        if src in samples and end:
            pending.setdefault((src, dst, int(end)), us)
        if dst in samples:
            for key, start in list(pending.items()):
                if key[:2] == (dst, src) and (int(ack) - key[2]) % (1 << 32) < (
                    1 << 31
                ):
                    samples[dst].append((us - start) / 1000)
                    del pending[key]
    return samples, len(pending)


@contextlib.contextmanager
def observe_acks(emit):
    # Only for 32 sequential echoes. A file avoids blocking tcpdump on a full pipe.
    with tempfile.TemporaryFile(mode="w+") as trace:
        with sp.Popen(
            [
                "tcpdump",
                "-i",
                "lo",
                "-tt",
                "-nn",
                "-S",
                "-s",
                "96",
                "--immediate-mode",
                "tcp and (port 32101 or port 32102)",
            ],
            stdout=trace,
            env=dict(os.environ, LC_ALL="C"),
            stderr=sp.PIPE,
            text=True,
        ) as process:
            try:
                if not any("listening on" in line for line in process.stderr):
                    raise RuntimeError("no loopback TCP observer")
                yield
                time.sleep(0.08)
            finally:
                process.send_signal(signal.SIGINT)
                errors = process.communicate(timeout=4)[1]
        trace.seek(0)
        samples, pending = ack_samples(trace)
        drops = re.search(r"(\d+) packets dropped by kernel", errors)
        emit(
            "ack_delay",
            ms=samples,
            unmatched=pending,
            drops=int(drops[1]) if drops else None,
        )


def udp(port, emit, burst):
    prefix = bytes(3) + ADDRESS if port else b""
    with contextlib.ExitStack() as stack:
        target = (SERVER, PORT)
        if port:
            c = stack.enter_context(socket.create_connection((LOCAL, port), timeout=3))
            c.sendall(bytes.fromhex("050100"))
            if exact(c, 2) != bytes.fromhex("0500"):
                raise RuntimeError("SOCKS greeting")
            c.sendall(bytes.fromhex("05030001000000000000"))
            address = exact(c, 10)
            if address[:4] != bytes.fromhex("05000001"):
                raise RuntimeError("UDP unavailable")
            target = (LOCAL, int.from_bytes(address[-2:], "big"))
        sock = stack.enter_context(socket.socket(type=socket.SOCK_DGRAM))
        sock.connect(target)
        times = []
        sent = 0
        token = os.urandom(1196)
        start = CLOCK()
        for block in range(32):
            pending = {}
            for _ in range(burst):
                data = prefix + sent.to_bytes(4, "big") + token
                pending[data] = CLOCK()
                sock.send(data)
                sent += 1
            deadline = time.monotonic() + 0.8
            while pending and time.monotonic() < deadline:
                sock.settimeout(max(0.001, deadline - time.monotonic()))
                try:
                    data = sock.recv(2048)
                except TimeoutError:
                    break
                if data in pending:
                    times.append((CLOCK() - pending.pop(data)) / 1e6)
        seconds = (CLOCK() - start) / 1e9
        emit(
            "udp",
            burst=burst,
            sent=sent,
            received=len(times),
            rtt_ms=times,
            seconds=seconds,
            mbps=len(times) * 1200 * 8 / seconds / 1e6,
            jitter_ms=sum(abs(x - y) for x, y in itertools.pairwise(times))
            / max(1, len(times) - 1),
        )


def tcp_counters(namespace):
    # Read only namespace-wide kernel counters, never endpoints or payloads.
    lines = sp.check_output(
        [*namespace, "cat", "/proc/net/netstat"], text=True
    ).splitlines()
    fields = (
        "TCPOFOQueue",
        "TCPOFODrop",
        "TCPSackRecovery",
        "TCPDSACKRecv",
        "TCPTimeouts",
    )
    for names, values in zip(lines[::2], lines[1::2]):
        if names.startswith("TcpExt:"):
            return {
                k: int(v) for k, v in zip(names.split(), values.split()) if k in fields
            }
    return {}


def run(mode, env, ns, uid, emit, lab, trials):
    if mode not in MODES or os.getpid() != 1:
        raise RuntimeError("requires private namespaces")
    resource.setrlimit(
        resource.RLIMIT_NOFILE, (8192, resource.getrlimit(resource.RLIMIT_NOFILE)[1])
    )
    download = mode.endswith("-video")
    sink = sp.Popen(
        [
            *ns[1],
            sys.executable,
            "-B",
            "performance.py",
            "--download" if download else "--echo",
        ],
        stdout=sp.PIPE,
    )
    if sink.stdout.readline() != b"ready\n":
        raise RuntimeError("missing bulk echo")
    emit(
        "env",
        kernel=platform.release(),
        arch=platform.machine(),
        cpus=os.cpu_count(),
        ram_kib=int(Path("/proc/meminfo").read_text().split()[1]),
        load=os.getloadavg(),
        cc=Path("/proc/sys/net/ipv4/tcp_congestion_control").read_text().strip(),
        algorithms=Path("/proc/sys/net/ipv4/tcp_available_congestion_control")
        .read_text()
        .split(),
    )
    # Apply route hints only to the synthetic inter-server link. The
    # loopback SOCKS socket and Core's connection to ENTRY are unchanged.
    if mode in ("exit_ack2", "both_ack2"):
        lab.call(
            *ns[1], "ip", "route", "add", "192.0.2.1/32", "dev", "peer", "quickack", "1"
        )
    if mode in ("jump_ack2", "both_ack2"):
        lab.call("ip", "route", "add", SERVER + "/32", "dev", "path1", "quickack", "1")
    if mode in ("local_ack2", "route3"):
        # Covers both the first sshd and the local SOCKS TCP connection.
        lab.call(
            "ip",
            "route",
            "replace",
            "local",
            "127.0.0.1/32",
            "dev",
            "lo",
            "table",
            "local",
            "src",
            "127.0.0.1",
            "quickack",
            "1",
        )
    reverse = mode.startswith("core-downlink")
    sender, receiver = (ns[1], []) if reverse else ([], ns[1])
    device = "peer" if reverse else "path1"
    # Only the sending namespace in the isolated guest. Never tune the host.
    if mode in ("core-min", "core-downlink-min"):
        lab.call(*sender, "sysctl", "-qw", "net.ipv4.tcp_min_rtt_wlen=1")
    initial = {
        "core-fresh": "delay 30ms 8ms",
        "core-downlink-fresh": "delay 30ms 8ms",
        "core-wan": "delay 10ms",
        "core-downlink-wan": "delay 10ms",
        "core-steady": "delay 30ms",
    }.get(mode)
    if initial:
        set_netem(initial, sender, device)
    owners = []
    profile = MATCHED.get(mode, mode)
    if mode != "direct" and not mode.startswith("direct-"):
        owners.append(Owner(mode, env, uid, emit, 32100, ns[1] if reverse else None))
        if mode == "multi":
            owners.append(Owner(mode, env, uid, emit, 32110))
    ports = [o.port for o in owners] or [None]
    if mode == "reserve":
        # The same synthetic address on the second exit is local to that exit.
        lab.call(*ns[2], "ip", "addr", "add", SERVER + "/32", "dev", "lo")
        other = sp.Popen(
            [*ns[2], sys.executable, "-B", "performance.py", "--echo"], stdout=sp.PIPE
        )
        if other.stdout.readline() != b"ready\n":
            raise RuntimeError("missing reserve sink")
        lab.inject("backup", ns)
        end = time.monotonic() + 15
        while owners[0].starts < 2 and time.monotonic() < end:
            time.sleep(0.025)
        if owners[0].starts < 2 or any(
            lab.probe(k) != 2 for k in ("tcp", "udp", "dns")
        ):
            raise RuntimeError("wrong exit")
        emit("reserve_verified", exit=2)

    def sample(stage, count):
        agents = []
        for path in Path("/proc").glob("[0-9]*/cmdline"):
            with contextlib.suppress(OSError):
                argv = path.read_bytes().split(b"\0")
                if argv[0].endswith(b"/secret-tunnel-agent") and any(
                    a.startswith(b"--stdio-v3") for a in argv
                ):
                    agents.append(process(int(path.parent.name), lab))
        emit(
            "profile",
            stage=stage,
            count=count,
            clients=[process(o.proc.pid, lab) for o in owners],
            agents=agents,
            mux=[o.metrics for o in owners],
            driver=process(os.getpid(), lab),
        )

    # Capture only the test destination on the client veth. Count packets via
    # tcpdump's kernel filter, discard payload and keep no addresses.
    capture = sp.Popen(
        [
            "tcpdump",
            "--immediate-mode",
            "-i",
            "path1",
            "-n",
            "-Q",
            "out",
            "-s",
            "80",
            "-w",
            "/dev/null",
            "dst",
            "port",
            str(PORT),
        ],
        stderr=sp.PIPE,
        text=True,
        env=dict(os.environ, LC_ALL="C"),
    )
    if "listening on" not in capture.stderr.readline():
        raise RuntimeError("capture unavailable")
    before = control()
    try:
        # Warm the forwarding path before timed transfers.
        async def warm():
            for port in ports:
                pair = await connect(port)
                await transfer(pair, 65536, download=download)
                pair[1].close()
                await pair[1].wait_closed()

        aio.run(warm())
        if profile in (
            "fixed",
            "delay",
            "ordered",
            "correlated",
            "upper",
            "lossy",
            "ramp",
        ):
            emit(
                "link_start",
                sender=tcp_counters(sender),
                receiver=tcp_counters(receiver),
            )
            args = {
                "delay": "delay 30ms 8ms",
                "ordered": "delay 30ms 8ms",
                "ramp": "delay 22ms",
                "correlated": "delay 30ms 8ms 99.9%",
                "upper": "delay 38ms",
                "fixed": "delay 30ms",
                "lossy": "loss 1%",
            }[profile]
            set_netem(args, sender, device)
            if mode == "ordered":
                # Test a FIFO child. Verify actual reordering separately at the receiver.
                lab.call(
                    "tc",
                    "qdisc",
                    "replace",
                    "dev",
                    "path1",
                    "parent",
                    "1:1",
                    "handle",
                    "10:",
                    "pfifo",
                    "limit",
                    "1000",
                )
        time.sleep(0.35)
        sample("warm", 0)
        levels = {
            "limit": [100, 10],
            "multi": [100, 500, 10],
            "slow": [10],
            "crash": [10],
            "fixed": [1, 10],
            "delay": [1, 10],
            "ordered": [1, 10],
            "correlated": [1, 10],
            "upper": [1, 10],
            "lossy": [1, 10],
            "small_window": [1, 10],
            "original3": [10],
            "pause3": [10],
            "legacy3": [10],
            "small3": [10],
            "fan3": [250],
            "drain3": [250],
            "ramp": [1, 10],
        }.get(profile, [1] if mode in LATENCY else LEVELS)
        valid = True
        for count in levels:
            if mode.endswith("-restore") and count == 10:
                # The same SSH socket must recover without a new handshake.
                if "-crash-" in mode:
                    Path("restored").touch()
                    time.sleep(0.25)
                set_netem("delay 1us", sender, device)
                emit("restored")
            if profile == "ramp":
                # Never shorten a live queue's delay. Allow the last step to
                # drain before resetting the next independent transfer.
                def set_delay(ms):
                    lab.call(
                        "tc",
                        "qdisc",
                        "change",
                        "dev",
                        "path1",
                        "root",
                        "netem",
                        "delay",
                        f"{ms}ms",
                    )
                    emit("delay_step", ms=ms)

                async def ramp():
                    for ms in range(24, 39, 2):
                        await aio.sleep(0.06)
                        await aio.to_thread(set_delay, ms)

                async def transfer_with_ramp(n):
                    result, _ = await aio.gather(
                        tcp(ports, n, mode, emit, sample), ramp()
                    )
                    return result

                set_delay(22)
                valid &= aio.run(transfer_with_ramp(count))
            else:
                valid &= aio.run(tcp(ports, count, mode, emit, sample))
            if mode in DIAGNOSTIC and not valid:
                break
            time.sleep(0.45)
            sample("drained", count)
            # Agent telemetry arrives every five seconds. Don't mistake the
            # last pre-recovery report for an active limit after recovery.
            if mode == "core-downlink-auto-restore":
                time.sleep(5.2)

        async def repeated():
            nonlocal valid
            for i in range(trials):
                valid &= await tcp(ports, 1, mode, emit, sample, i)
                if mode in DIAGNOSTIC and not valid:
                    break

        if trials and (valid or mode not in DIAGNOSTIC):
            sample("repeat_start", 1)
            aio.run(repeated())
            time.sleep(0.5)
            sample("repeated", 1)
        if mode == "multi":

            async def isolate():
                # Keep the second client's flow open while the first dies.
                peer = await connect(ports[1])
                await transfer(peer, 65536)
                owners[0].proc.kill()
                owners[0].proc.wait(timeout=5)
                await transfer(peer, 65536)
                peer[1].close()
                await peer[1].wait_closed()
                if owners[1].starts != 1:
                    raise RuntimeError("unrelated owner restarted")
                emit("peer_survived")

            aio.run(isolate())
            owners.pop(0)
            ports.pop(0)
        if mode == "crash":

            async def crash():
                pairs = await aio.gather(*(connect(ports[0]) for _ in range(10)))
                pending = [aio.create_task(transfer(p, 2**21)) for p in pairs]
                await aio.sleep(0.02)
                os.kill(lab.agent_pid(), signal.SIGKILL)
                start = CLOCK()
                results = await aio.gather(*pending, return_exceptions=True)
                for p in pairs:
                    p[1].close()
                while owners[0].starts < 2 and CLOCK() - start < 15e9:
                    await aio.sleep(0.025)
                if owners[0].starts < 2:
                    raise RuntimeError("no replacement")
                await warm()
                emit(
                    "restart",
                    ms=(CLOCK() - start) / 1e6,
                    interrupted=sum(isinstance(v, BaseException) for v in results),
                )

            aio.run(crash())
        if valid or mode not in DIAGNOSTIC:
            with observe_acks(emit) if mode in ACK_TRACE else contextlib.nullcontext():
                udp(ports[0], emit, 1)
            udp(ports[0], emit, 32)
        time.sleep(0.5)
        sample("end", 0)
    finally:
        if profile in (
            "fixed",
            "delay",
            "ordered",
            "correlated",
            "upper",
            "lossy",
            "ramp",
        ):
            emit(
                "link_end", sender=tcp_counters(sender), receiver=tcp_counters(receiver)
            )
            lab.call(*sender, "tc", "qdisc", "del", "dev", device, "root")
        for owner in owners:
            owner.close()
        after = control()
        time.sleep(0.25)
        capture.send_signal(signal.SIGINT)
        stats = capture.communicate(timeout=4)[1].splitlines()
        counts = [
            int(line.split()[0])
            for line in stats
            if line.split() and line.split()[0].isdigit()
        ]
        packets, _, drops = counts if len(counts) == 3 else (None, None, None)
        emit("capture", packets=packets, drops=drops, before=before, after=after)
        sample("stopped", 0)
        if mode == "reserve":
            # A local REJECT hides the reset from the old sshd. Restore the
            # path and sample whether the remote process really went away.
            lab.call("iptables", "-F", "OUTPUT")
            for elapsed in range(1, 31):
                time.sleep(1)
                if elapsed in (1, 5, 15, 30):
                    sample("restored", elapsed)
    calibrated = not owners or (before and after and packets == 2 and drops == 0)
    emit("finished", completed=True, tcp_ok=valid, calibrated=calibrated)
    if not valid or not calibrated:
        raise SystemExit(2)


if __name__ == "__main__" and sys.argv[1:] in (["--echo"], ["--download"]):
    if os.stat("/proc/self/ns/net").st_ino == os.stat("/proc/1/ns/net").st_ino:
        raise RuntimeError("must be in the exit namespace")
    aio.run(serve(sys.argv[1] == "--download"))
