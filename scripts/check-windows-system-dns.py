#!/usr/bin/env python3
"""Isolated Windows DNS/WinDivert proof. Temporarily affects system port 53.

Run only on a disposable Windows runner. No adapter/NRPT settings are changed.
Only synthetic .test names receive answers; other names receive SERVFAIL while
the short test is active. All handles are process-owned and closed on exit.
"""
import argparse
from collections import deque
import ctypes
import json
import os
from pathlib import Path
import secrets
import select
import socket
import struct
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
ANSWER = "203.0.113.77"


def read_exact(sock, count):
    result = b""
    while len(result) < count:
        part = sock.recv(count - len(result))
        if not part:
            raise OSError("EOF")
        result += part
    return result


def socks_address(sock, atyp):
    if atyp == 1:
        return read_exact(sock, 4)
    if atyp == 4:
        return read_exact(sock, 16)
    if atyp == 3:
        return read_exact(sock, read_exact(sock, 1)[0])
    raise ValueError("Invalid SOCKS address")


class Socks:
    """Local fake exit: preserve DNS IDs/questions, never resolve a real name."""
    def __init__(self, prefix, port=0, udp_port=0):
        self.prefix = prefix
        self.closed = threading.Event()
        self.lock = threading.Lock()
        self.clients = set()
        self.queries = 0
        self.udp_queries = 0
        self.tcp_queries = 0
        self.query_names = {}
        self.response_delay = 0
        self.workers = threading.BoundedSemaphore(16)
        self.tcp = socket.socket()
        self.tcp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.tcp.bind(("127.0.0.1", port))
        self.tcp.listen(16)
        self.tcp.settimeout(.2)
        self.port = self.tcp.getsockname()[1]
        self.udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.udp.bind(("127.0.0.1", udp_port))
        self.udp.settimeout(.2)
        self.udp_port = self.udp.getsockname()[1]
        self.threads = [threading.Thread(target=self.accept, daemon=True),
                        threading.Thread(target=self.datagrams, daemon=True)]
        for thread in self.threads:
            thread.start()

    def answer(self, body, protocol):
        if len(body) < 17 or struct.unpack_from("!H", body, 4)[0] != 1:
            raise ValueError("Invalid test DNS query")
        pos, labels = 12, []
        while pos < len(body) and body[pos]:
            size = body[pos]
            if size > 63 or pos + size + 1 >= len(body):
                raise ValueError("Invalid test DNS question")
            labels.append(body[pos + 1:pos + 1 + size].decode("ascii").lower())
            pos += size + 1
        end = pos + 5
        if end > len(body):
            raise ValueError("Truncated DNS question")
        ours = ".".join(labels).startswith(self.prefix + "-") and labels[-1] == "test"
        qtype, qclass = struct.unpack_from("!HH", body, pos + 1)
        record = ours and qtype == 1 and qclass == 1
        with self.lock:
            if ours:
                self.queries += 1
                name = ".".join(labels)
                self.query_names[name] = self.query_names.get(name, 0) + 1
                if protocol == "udp":
                    self.udp_queries += 1
                else:
                    self.tcp_queries += 1
        flags = 0x8180 if ours else 0x8182  # No fabricated answers for runner services.
        response = body[:2] + struct.pack("!5H", flags, 1, int(record), 0, 0) + body[12:end]
        if record:
            response += b"\xc0\x0c" + struct.pack("!HHIH", 1, 1, 0, 4) + socket.inet_aton(ANSWER)
        return response

    def accept(self):
        while not self.closed.is_set():
            try:
                client, _ = self.tcp.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            if not self.workers.acquire(blocking=False):
                client.close()
                continue
            with self.lock:
                self.clients.add(client)
            threading.Thread(target=self.connection, args=(client,), daemon=True).start()

    def connection(self, client):
        try:
            client.settimeout(4)
            version, methods = read_exact(client, 2)
            assert version == 5
            read_exact(client, methods)
            client.sendall(b"\x05\x00")
            version, command, _, atyp = read_exact(client, 4)
            socks_address(client, atyp)
            port = struct.unpack("!H", read_exact(client, 2))[0]
            if command == 3:
                client.sendall(b"\x05\x00\x00\x01\x7f\x00\x00\x01" + struct.pack("!H", self.udp_port))
                client.settimeout(.2)
                while not self.closed.is_set():
                    try:
                        if not client.recv(1):
                            break
                    except socket.timeout:
                        continue
            elif command == 1 and port == 53:
                client.sendall(b"\x05\x00\x00\x01\x7f\x00\x00\x01\x00\x00")
                while not self.closed.is_set():
                    size = struct.unpack("!H", read_exact(client, 2))[0]
                    response = self.answer(read_exact(client, size), "tcp")
                    client.sendall(struct.pack("!H", len(response)) + response)
        except (OSError, ValueError, AssertionError, struct.error):
            pass
        finally:
            with self.lock:
                self.clients.discard(client)
            client.close()
            self.workers.release()

    def datagrams(self):
        while not self.closed.is_set():
            try:
                data, peer = self.udp.recvfrom(65535)
                if len(data) < 10 or data[:3] != b"\0\0\0":
                    continue
                atyp = data[3]
                offset = 10 if atyp == 1 else 22 if atyp == 4 else 7 + data[4] if atyp == 3 else 0
                if not offset or len(data) <= offset:
                    continue
                response = data[:offset] + self.answer(data[offset:], "udp")
                if self.response_delay:
                    self.closed.wait(self.response_delay)
                self.udp.sendto(response, peer)
            except socket.timeout:
                continue
            except (OSError, ValueError, struct.error):
                if self.closed.is_set():
                    break

    def stop(self):
        self.closed.set()
        self.tcp.close()
        self.udp.close()
        for thread in self.threads:
            thread.join(1)
        with self.lock:
            clients = list(self.clients)
        for client in clients:
            try:
                client.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            client.close()


class WinDivert:
    def __init__(self, component):
        from ctypes import wintypes
        self.dll = ctypes.CDLL(str(component / "WinDivert.dll"), use_last_error=True)
        self.dll.WinDivertOpen.argtypes = [ctypes.c_char_p, ctypes.c_int, ctypes.c_int16, ctypes.c_uint64]
        self.dll.WinDivertOpen.restype = wintypes.HANDLE
        self.dll.WinDivertClose.argtypes = [wintypes.HANDLE]
        self.dll.WinDivertClose.restype = wintypes.BOOL
        self.dll.WinDivertShutdown.argtypes = [wintypes.HANDLE, ctypes.c_int]
        self.dll.WinDivertShutdown.restype = wintypes.BOOL
        self.dll.WinDivertRecv.argtypes = [wintypes.HANDLE, ctypes.c_void_p, ctypes.c_uint,
                                         ctypes.POINTER(ctypes.c_uint), ctypes.c_void_p]
        self.dll.WinDivertRecv.restype = wintypes.BOOL

    def open(self, expression, priority, flags):
        handle = self.dll.WinDivertOpen(expression.encode("ascii"), 0, priority, flags)
        if not handle or handle == ctypes.c_void_p(-1).value:
            raise OSError(ctypes.get_last_error(), "WinDivertOpen unavailable")
        return handle


class Observer:
    def __init__(self, api, priority, expression, sample_headers=False):
        self.api = api
        self.handle = api.open(expression, priority, 1 | 4)  # SNIFF + RECV_ONLY
        self.patterns = {}
        self.counts = {}
        self.count = 0
        self.error = 0
        self.sample_headers = sample_headers
        self.samples = []
        self.closed = threading.Event()
        self.lock = threading.Lock()
        self.thread = threading.Thread(target=self.read, daemon=True)
        self.thread.start()

    def watch(self, label, name):
        encoded = b"".join(bytes([len(part)]) + part.encode("ascii") for part in name.rstrip(".").split(".")) + b"\0"
        with self.lock:
            self.patterns[label] = encoded
            self.counts[label] = 0

    def read(self):
        packet, address, length = ctypes.create_string_buffer(65575), ctypes.create_string_buffer(128), ctypes.c_uint()
        while not self.closed.is_set():
            if not self.api.dll.WinDivertRecv(self.handle, packet, len(packet), ctypes.byref(length), address):
                if not self.closed.is_set():
                    self.error = ctypes.get_last_error()
                break
            raw = packet.raw[:length.value]
            body = raw.lower()
            with self.lock:
                self.count += 1
                if self.sample_headers and len(self.samples) < 8 and len(raw) >= 20 and raw[0] >> 4 == 4:
                    # Diagnostics for synthetic probes only: no payload or real
                    # source/destination addresses are retained in the report.
                    offset = (raw[0] & 15) * 4
                    sample = {'protocol': raw[9], 'bytes': len(raw), 'impostor': bool(address.raw[10] & 8)}
                    if raw[9] in (6, 17) and len(raw) >= offset + 4:
                        sample['source_port'], sample['destination_port'] = struct.unpack_from('!HH', raw, offset)
                    if raw[9] == 6 and len(raw) >= offset + 14:
                        sample['tcp_flags'] = raw[offset + 13]
                    self.samples.append(sample)
                for label, pattern in self.patterns.items():
                    if pattern in body:
                        self.counts[label] += 1

    def stop(self):
        self.closed.set()
        self.api.dll.WinDivertShutdown(self.handle, 1)
        self.thread.join(3)
        self.api.dll.WinDivertClose(self.handle)


def start_ready(arguments, directory, marker):
    child = subprocess.Popen(arguments, cwd=directory, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    ready = threading.Event()
    recent = deque(maxlen=12)
    def logs():
        for line in child.stdout:
            recent.append(line.decode("utf-8", errors="replace").strip())
            if marker in line:
                ready.set()
    threading.Thread(target=logs, daemon=True).start()
    if not ready.wait(12):
        child.kill()
        child.wait(5)
        raise RuntimeError("Child did not acknowledge startup: " + " | ".join(recent))
    return child


def start_cli(component, profile):
    return start_ready([str(component / "ProxyBridge_CLI.exe"), "--profile", str(profile), "--verbose", "1"],
                       component, b"ProxyBridge is running.")


def stop_cli(child):
    if child is None:
        return
    if child.poll() is None:
        try:
            child.stdin.write(b"stop\n")
            child.stdin.flush()
            child.wait(7)
        except (OSError, subprocess.TimeoutExpired):
            child.kill()
            child.wait(5)
    child.stdin.close()
    child.stdout.close()


def query(name, tcp=False, timeout=8, system_api=False):
    expression = (f"[System.Net.Dns]::GetHostAddresses('{name}').IPAddressToString" if system_api else
                  f"(Resolve-DnsName -Name '{name}' -Type A -DnsOnly -NoHostsFile "
                  f"-QuickTimeout {'-TcpOnly' if tcp else ''} -ErrorAction Stop).IPAddress")
    command = "$ErrorActionPreference='Stop'; " + expression
    try:
        result = subprocess.run(["powershell.exe", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", command],
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
        return result.returncode == 0 and ANSWER in result.stdout.decode(errors="replace")
    except subprocess.TimeoutExpired:
        return False


def concurrent_dns(prefix, high, low, count=16, identical=False, ipv6=None):
    # All clients deliberately use the same transaction ID and DNS destination.
    # Returning an answer to the most recently active socket is not sufficient.
    clients, questions, pending, received = [], {}, set(), set()
    wrong = 0
    try:
        for index in range(count):
            name = prefix + ("-identical.test." if identical else f"-parallel-{index}.test.")
            high.watch(f"parallel-{index}", name)
            question = b"".join(bytes([len(part)]) + part.encode("ascii") for part in name.rstrip(".").split(".")) + b"\0" + struct.pack("!HH", 1, 1)
            payload = struct.pack("!6H", 0x6159, 0x0100, 1, 0, 0, 0) + question
            client = socket.socket(socket.AF_INET6 if ipv6 else socket.AF_INET, socket.SOCK_DGRAM)
            clients.append(client)
            client.bind((ipv6["address"], 0, 0, ipv6["scope"]) if ipv6 else ("0.0.0.0", 0))
            client.setblocking(False)
            questions[client] = question
            pending.add(client)
            client.sendto(payload, ("fe80::5353", 53, 0, ipv6["scope"]) if ipv6 else ("203.0.113.53", 53))
        deadline = time.monotonic() + 5
        while pending and time.monotonic() < deadline:
            ready, _, _ = select.select(clients, [], [], min(.2, max(0, deadline - time.monotonic())))
            for client in ready:
                response, peer = client.recvfrom(65535)
                question = questions[client]
                valid_peer = (peer[0].split("%")[0] == "fe80::5353" and peer[1] == 53 and peer[3] == ipv6["scope"]) if ipv6 else peer == ("203.0.113.53", 53)
                valid = (valid_peer and response[:2] == b"\x61\x59"
                         and response[12:12+len(question)] == question
                         and response[-4:] == socket.inet_aton(ANSWER))
                if valid:
                    received.add(client)
                    pending.discard(client)
                else:
                    wrong += 1
        result = {"clients":count,"answered":len(received),"wrong_receiver":wrong}
        assert len(received) == count and not wrong, "Concurrent DNS delivery failed: " + json.dumps(result)
        assert low.count == 0 and not low.error and not high.error, "Concurrent DNS escaped the guard"
        return result
    finally:
        for client in clients:
            client.close()


def ipv6_control(api):
    # Read capability only; never edit an adapter, route, DNS, or firewall setting.
    command = ("Get-NetIPAddress -AddressFamily IPv6 | Where-Object { "
               "$_.IPAddress -like 'fe80:*' -and $_.InterfaceIndex -ne 1 -and $_.AddressState -eq 'Preferred' } "
               "| Select-Object -First 1 IPAddress,InterfaceIndex | ConvertTo-Json -Compress")
    try:
        output = subprocess.run(["powershell.exe","-NoProfile","-NonInteractive","-Command",command],
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=10)
        item = json.loads(output.stdout.decode(errors="replace") or "null")
    except (ValueError, subprocess.TimeoutExpired):
        return None, "IPv6 interface discovery unavailable"
    if output.returncode or not isinstance(item, dict):
        return None, "No preferred link-local IPv6 interface on the runner"
    link = {"address":item["IPAddress"].split("%")[0],"scope":int(item["InterfaceIndex"])}
    socket.inet_pton(socket.AF_INET6, link["address"])
    observer = Observer(api, -2000, "outbound and not loopback and ipv6 and udp.DstPort == 53")
    try:
        with socket.socket(socket.AF_INET6,socket.SOCK_DGRAM) as client:
            client.bind((link["address"],0,0,link["scope"]))
            client.sendto(b"st-dns-ipv6-baseline",("fe80::5353",53,0,link["scope"]))
        deadline = time.monotonic() + 3
        while not observer.count and time.monotonic() < deadline:
            time.sleep(.02)
        if observer.error:
            raise RuntimeError("IPv6 packet observer failed")
        if not observer.count:
            return None, "Runner did not produce an outbound link-local IPv6 packet"
        return link, None
    except OSError as error:
        return None, f"Runner IPv6 route unavailable (socket error {error.errno})"
    finally:
        observer.stop()


def run(component, guard_exe):
    api = WinDivert(component)
    baseline = Observer(api, -2000, "outbound and udp.DstPort == 53 and ip.DstAddr == 203.0.113.53")
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
            probe.sendto(b"st-dns-baseline", ("203.0.113.53", 53))
        deadline = time.monotonic() + 3
        while not baseline.count and time.monotonic() < deadline:
            time.sleep(.02)
        assert baseline.count > 0 and not baseline.error, "Physical capture control failed"
    finally:
        baseline.stop()
    ipv6_link, ipv6_reason = ipv6_control(api)

    expression = (ROOT / "src-tauri/src/windows_dns_filter.txt").read_text().strip()
    guard = start_ready([str(guard_exe), str(component)], component, b"DNS_GUARD_READY")
    high = low = main = secondary = child = None
    prefix = "st-dns-" + secrets.token_hex(4)
    checks = []
    try:
        high, low = Observer(api, 200, expression), Observer(api, -2000, expression)
        main, secondary = Socks(prefix), Socks(prefix)
        with tempfile.TemporaryDirectory(prefix="st-dns-proof-") as temp:
            profile = Path(temp) / "test.pbprofile"
            # Reverse config order proves that profile IDs are mapped, not guessed.
            profile.write_text(json.dumps({"Version":"1.0", "SecretTunnelSystemDns":True,
                "ProxyConfigs":[{"Id":i,"Type":"SOCKS5","Host":"127.0.0.1","Port":str(p),"SendDomainToProxy":False}
                                for i,p in [(2,secondary.port),(1,main.port)]],
                "ProxyRules":[{"Name":"Other applications direct","ProcessName":"*","TargetHosts":"*",
                               "TargetPorts":"*","TargetDomains":"*","Protocol":"BOTH","Action":"DIRECT","IsEnabled":True}]}))
            child = start_cli(component, profile)
            def probe(label, expected, tcp=False, system_api=False):
                name = prefix + "-" + label + ".test."
                high.watch(label, name)
                ok = query(name, tcp=tcp, timeout=8 if expected else 3, system_api=system_api)
                assert ok == expected, label + ": unexpected system DNS result"
                deadline = time.monotonic() + 1
                while not high.counts[label] and time.monotonic() < deadline:
                    time.sleep(.02)
                assert high.counts[label] > 0, label + ": probe never reached the capture point"
                assert low.count == 0 and not high.error and not low.error, label + ": direct port-53 traffic escaped"
                checks.append(label)
            probe("udp", True)
            probe("tcp", True, tcp=True)
            probe("system-api", True, system_api=True)
            assert main.udp_queries > 0 and main.tcp_queries > 0, "Both DNS transports were not exercised"
            protocols = {"udp": main.udp_queries, "tcp": main.tcp_queries}
            assert main.queries > 0 and secondary.queries == 0, "DNS did not use the main SOCKS"
            main.response_delay = .1
            concurrency = concurrent_dns(prefix, high, low)
            identical = concurrent_dns(prefix, high, low, identical=True)
            ipv6 = ({"status":"PASS", **concurrent_dns(prefix, high, low, ipv6=ipv6_link)}
                    if ipv6_link else {"status":"SKIP","reason":ipv6_reason})
            main.response_delay = 0
            checks.extend(["concurrent-udp", "identical-query-fanout"])
            if ipv6_link:
                checks.append("ipv6-link-local")
            main_port, udp_port = main.port, main.udp_port
            main.stop()
            probe("socks-down", False)
            main = Socks(prefix, main_port, udp_port)
            # Reopen the CLI as a graceful reload while keeping the parent guard.
            stop_cli(child)
            child = start_cli(component, profile)
            probe("socks-restored", True)
            child.kill()
            child.wait(5)
            stop_cli(child)
            child = None
            probe("cli-killed", False)
            child = start_cli(component, profile)
            probe("cli-restored", True)
            protected_dns_packets = low.count
            # Explicit stop must release the real guard, not leave the machine
            # with a hidden firewall rule. Send only a synthetic documentation-IP
            # probe after both owned processes have stopped.
            stop_cli(child)
            child = None
            stop_cli(guard)
            guard = None
            release_name = prefix + "-guard-stopped.test."
            low.watch("guard-stopped", release_name)
            question = b"".join(bytes([len(part)]) + part.encode("ascii") for part in release_name.rstrip(".").split(".")) + b"\0"
            payload = struct.pack("!6H", 1, 0x0100, 1, 0, 0, 0) + question + struct.pack("!HH", 1, 1)
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe_socket:
                probe_socket.sendto(payload, ("203.0.113.53", 53))
            deadline = time.monotonic() + 3
            while not low.counts["guard-stopped"] and time.monotonic() < deadline:
                time.sleep(.02)
            assert low.counts["guard-stopped"] > 0 and not low.error, "Explicit stop did not restore ordinary DNS"
            checks.append("guard-stopped")
            return {"status":"PASS", "scenarios":checks, "physical_dns_after_guard":protected_dns_packets,
                    "synthetic_packets_after_explicit_stop":low.counts["guard-stopped"],
                    "initial_dns_transports":protocols,
                    "concurrent_dns":concurrency,
                    "identical_queries":identical,
                    "ipv6_link_local":ipv6,
                    "main_proxy_queries":main.queries, "secondary_proxy_queries":secondary.queries,
                    "scope":"actual Windows DNS, production Rust guard and native CLI; local fake SOCKS exit, no SSH server"}
    finally:
        stop_cli(child)
        stop_cli(guard)
        for observer in [high, low]:
            if observer:
                observer.stop()
        for server in [main, secondary]:
            if server:
                server.stop()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--component", type=Path, required=True)
    parser.add_argument("--guard-exe", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("This proof requires an isolated Windows host")
    result = {"status":"FAIL"}
    try:
        result = run(args.component.resolve(), args.guard_exe.resolve())
    except BaseException as error:
        result["reason"] = str(error)
        raise
    finally:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))
