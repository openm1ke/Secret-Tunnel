#!/usr/bin/env python3
"""Exercise the actual CLI/DLL on a keeper-owned capture context.

Research only: documentation-IP DNS probes plus native relay tuples. No service,
SSH server, production per-app policy or keeper-failure guarantee is installed.
"""
import argparse
from collections import deque
import ctypes
from ctypes import wintypes as wt
import importlib.util
from itertools import chain
import json
import os
from pathlib import Path
import queue
import secrets
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

spec = importlib.util.spec_from_file_location('dns_proof', Path(__file__).with_name('check-windows-system-dns.py'))
proof = importlib.util.module_from_spec(spec)
spec.loader.exec_module(proof)

DESTINATION = '203.0.113.53'
DNS_FILTER = f'outbound and not loopback and ip.DstAddr == {DESTINATION} and (udp.DstPort == 53 or tcp.DstPort == 53)'
DIRECT_FILTER = f'outbound and not loopback and ip.DstAddr == {DESTINATION} and udp.DstPort == 53453'
# Include the engine's TCP reverse NAT and UDP relay endpoints. Capture only
# synthetic destinations and these test relay tuples, not the runner's Internet.
CAPTURE_FILTER = ('not impostor and (' + DNS_FILTER + ' or ' + DIRECT_FILTER +
                  ' or (tcp and (tcp.SrcPort == 34010 or tcp.DstPort == 34010))'
                  ' or (udp and (udp.SrcPort == 34011 or udp.DstPort == 34011)))')


def kernel():
    api = ctypes.WinDLL('kernel32', use_last_error=True)
    api.GetCurrentProcess.restype = wt.HANDLE
    api.DuplicateHandle.argtypes = [wt.HANDLE, wt.HANDLE, wt.HANDLE, ctypes.POINTER(wt.HANDLE), wt.DWORD, wt.BOOL, wt.DWORD]
    api.DuplicateHandle.restype = wt.BOOL
    api.CloseHandle.argtypes = [wt.HANDLE]
    api.CloseHandle.restype = wt.BOOL
    return api


def transfer(child, handle):
    api = kernel()
    # Popen retains the original CreateProcess handle. Do not resolve a PID
    # supplied by another process or reopen a potentially recycled identifier.
    process = wt.HANDLE(int(child._handle))
    remote = wt.HANDLE()
    if not api.DuplicateHandle(api.GetCurrentProcess(), handle, process, ctypes.byref(remote), 0, False, 2):
        raise ctypes.WinError(ctypes.get_last_error())
    child.stdin.write((str(remote.value) + '\n').encode())
    child.stdin.flush()


class Worker:
    def __init__(self, component, profile, handle, library=False, malformed=None, withhold=False):
        command = ([sys.executable, str(Path(__file__).resolve()), '--native-worker', '--component', str(component),
                    '--socks-port', str(profile[1])] if library else
                   [str(component / 'ProxyBridge_CLI.exe'), '--profile', str(profile[0]), '--verbose', '1', '--capture-stdin'])
        self.child = subprocess.Popen(command, cwd=component, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.lines = deque(maxlen=24)
        self.handle_counts = []
        self.events = queue.Queue()
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()
        try:
            if withhold:
                pass
            elif malformed is None:
                transfer(self.child, handle)
            else:
                self.child.stdin.write(malformed)
                self.child.stdin.flush()
                self.child.stdin.close()
        except BaseException:
            self.close()
            raise

    def read(self):
        for line in self.child.stdout:
            text = line.decode(errors='replace').strip()
            self.lines.append(text)
            if 'ProxyBridge is running.' in text or text == 'NATIVE_READY':
                self.events.put('ready')
            elif text.startswith('NATIVE_STOPPED '):
                self.handle_counts.append(int(text.split()[1]))
                self.events.put('stopped')

    def wait(self, marker):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            try:
                if self.events.get(timeout=.1) == marker:
                    return
            except queue.Empty:
                pass
            if self.child.poll() is not None:
                break
        raise AssertionError(f'Native worker did not report {marker}: ' + ' | '.join(self.lines))

    def send(self, command):
        self.child.stdin.write(command.encode() + b'\n')
        self.child.stdin.flush()

    def close(self):
        if self.child.poll() is None:
            self.child.kill()
        self.child.wait(5)
        if not self.child.stdin.closed:
            self.child.stdin.close()
        self.reader.join(3)
        self.child.stdout.close()


def native_worker(component, socks_port):
    # Load the same production DLL as the CLI; keep the directory cookie alive.
    with os.add_dll_directory(str(component)):
        core = ctypes.CDLL(str(component / 'ProxyBridgeCore.dll'), use_last_error=True)
        core.ProxyBridge_AddProxyConfig.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_uint16,
                                                    ctypes.c_char_p, ctypes.c_char_p, ctypes.c_int]
        core.ProxyBridge_AddProxyConfig.restype = ctypes.c_uint32
        core.ProxyBridge_AddRule.argtypes = [ctypes.c_char_p] * 4 + [ctypes.c_int, ctypes.c_int, ctypes.c_uint32, wt.BOOL]
        core.ProxyBridge_AddRule.restype = ctypes.c_uint32
        core.ProxyBridge_SetSystemDnsProxy.argtypes = [ctypes.c_uint32]
        core.ProxyBridge_SetSystemDnsProxy.restype = wt.BOOL
        core.ProxyBridge_StartWithCapture.argtypes = [wt.HANDLE]
        core.ProxyBridge_StartWithCapture.restype = wt.BOOL
        core.ProxyBridge_Stop.restype = wt.BOOL
        assert not core.ProxyBridge_StartWithCapture(None)
        assert not core.ProxyBridge_StartWithCapture(wt.HANDLE(-1))
        api = kernel()
        api.GetProcessHandleCount.argtypes = [wt.HANDLE, ctypes.POINTER(wt.DWORD)]
        api.GetProcessHandleCount.restype = wt.BOOL
        api.CreateEventW.argtypes = [wt.LPVOID, wt.BOOL, wt.BOOL, wt.LPCWSTR]
        api.CreateEventW.restype = wt.HANDLE
        ordinary = api.CreateEventW(None, True, False, None)
        assert ordinary
        try:
            assert not core.ProxyBridge_StartWithCapture(ordinary), 'Non-WinDivert handle was accepted'
        finally:
            api.CloseHandle(ordinary)
        proxy = core.ProxyBridge_AddProxyConfig(1, b'127.0.0.1', socks_port, b'', b'', 0)
        assert proxy and core.ProxyBridge_SetSystemDnsProxy(proxy)
        assert core.ProxyBridge_AddRule(b'*', b'*', b'*', b'*', 2, 1, 0, False)
        handle = int(sys.stdin.buffer.readline().strip())
        active = False
        try:
            for command in chain((b'start',), list_commands()):
                if command == b'start':
                    assert not active and core.ProxyBridge_StartWithCapture(handle), ctypes.get_last_error()
                    active = True
                    assert not core.ProxyBridge_StartWithCapture(handle), 'Second Start replaced active capture'
                    print('NATIVE_READY', flush=True)
                elif command == b'stop':
                    assert active and core.ProxyBridge_Stop()
                    active = False
                    count = wt.DWORD()
                    assert api.GetProcessHandleCount(api.GetCurrentProcess(), ctypes.byref(count))
                    print('NATIVE_STOPPED', count.value, flush=True)
                else:
                    raise ValueError('Unknown native worker command')
        finally:
            if active:
                core.ProxyBridge_Stop()
            kernel().CloseHandle(handle)


def list_commands():
    # Read lazily: the parent coordinates each Stop/Start with packet observers.
    for line in sys.stdin.buffer:
        yield line.strip()


def question(name):
    return (struct.pack('!6H', 0x1234, 0x100, 1, 0, 0, 0) +
            b''.join(bytes([len(part)]) + part.encode() for part in name.rstrip('.').split('.')) + b'\0\0\1\0\1')


def tcp_session(name):
    payload = question(name)
    client = socket.socket()
    try:
        client.settimeout(4)
        client.connect((DESTINATION, 53))
        client.sendall(struct.pack('!H', len(payload)) + payload)
        size = struct.unpack('!H', proof.read_exact(client, 2))[0]
        answer = proof.read_exact(client, size)
        assert answer[:2] == payload[:2] and answer[12:len(payload)] == payload[12:]
        assert answer[-4:] == socket.inet_aton(proof.ANSWER)
        return client
    except BaseException:
        client.close()
        raise


def query(name, tcp=False):
    payload = question(name)
    kind = socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM
    with socket.socket(socket.AF_INET, kind) as client:
        client.settimeout(4)
        if tcp:
            client.connect((DESTINATION, 53))
            client.sendall(struct.pack('!H', len(payload)) + payload)
            size = struct.unpack('!H', proof.read_exact(client, 2))[0]
            answer = proof.read_exact(client, size)
        else:
            client.sendto(payload, (DESTINATION, 53))
            answer, peer = client.recvfrom(65535)
            assert peer == (DESTINATION, 53), peer
    assert answer[:2] == payload[:2] and answer[12:len(payload)] == payload[12:]
    assert answer[-4:] == socket.inet_aton(proof.ANSWER), 'Native proxy answer was not delivered'


def raw_probe(observer, prefix, label, port=53453):
    name = prefix + '-' + label + '.test.'
    observer.watch(label, name)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.sendto(question(name), (DESTINATION, port))


def wait_forwarded(observer, label):
    deadline = time.monotonic() + 3
    while not observer.counts[label] and time.monotonic() < deadline:
        time.sleep(.02)
    assert observer.counts[label] > 0 and not observer.error, label + ': physical control did not pass'


class ProbeLoad:
    def __init__(self, prefix):
        self.done = threading.Event()
        self.ready = threading.Event()
        self.sent = 0
        self.error = None
        self.prefix = prefix
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def run(self):
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
                while not self.done.is_set():
                    name = self.prefix + f'-load-{self.sent}.test.'
                    client.sendto(question(name), (DESTINATION, 53))
                    self.sent += 1
                    if self.sent >= 10:
                        self.ready.set()
                    self.done.wait(.01)
        except BaseException as error:
            self.error = error
            self.ready.set()

    def close(self):
        self.done.set()
        self.thread.join(3)

    def stop(self):
        self.close()
        assert not self.thread.is_alive() and self.error is None, self.error
        assert self.sent >= 10, 'Stop-under-load did not generate enough probes'


def assert_held(dns, direct, prefix, label, queue_ms):
    raw_probe(direct, prefix, label)
    raw_probe(dns, prefix, label, 53)
    # TCP SYNs have no DNS question to correlate, so inspect the total count too.
    with socket.socket() as client:
        client.settimeout(.1)
        client.connect_ex((DESTINATION, 53))
    deadline = time.monotonic() + queue_ms / 1000 + .3
    while time.monotonic() < deadline:
        assert not direct.counts[label] and not dns.count, (
            label + ': direct=' + str(direct.counts[label]) + ', dns=' + str(dns.count) +
            ', headers=' + json.dumps(dns.samples))
        assert not dns.error and not direct.error, 'Independent observer failed'
        time.sleep(.02)


def run(component):
    api = proof.WinDivert(component)
    api.dll.WinDivertGetParam.argtypes = [wt.HANDLE, ctypes.c_int, ctypes.POINTER(ctypes.c_uint64)]
    api.dll.WinDivertGetParam.restype = wt.BOOL
    prefix = 'st-native-' + secrets.token_hex(4)
    handle = worker = socks = load = live_tcp = None
    dns = proof.Observer(api, -2000, DNS_FILTER)
    direct = proof.Observer(api, -2000, DIRECT_FILTER)
    checks, stop_ms, handle_counts = [], {}, []
    try:
        raw_probe(dns, prefix, 'baseline-dns', 53)
        wait_forwarded(dns, 'baseline-dns')
        raw_probe(direct, prefix, 'baseline-direct')
        wait_forwarded(direct, 'baseline-direct')
        # A fresh observer makes the protected total independent of the baseline.
        dns.stop()
        dns = proof.Observer(api, -2000, DNS_FILTER, sample_headers=True)
        handle = api.open(CAPTURE_FILTER, 123, 0)
        queue_ms = ctypes.c_uint64()
        assert api.dll.WinDivertGetParam(handle, 1, ctypes.byref(queue_ms))
        assert 1 <= queue_ms.value <= 16000
        socks = proof.Socks(prefix)
        with tempfile.TemporaryDirectory(prefix='st-native-handoff-') as name:
            profile = Path(name) / 'test.pbprofile'
            profile.write_text(json.dumps({'Version': '1.0', 'SecretTunnelSystemDns': True,
                'ProxyConfigs': [{'Id': 1, 'Type': 'SOCKS5', 'Host': '127.0.0.1', 'Port': str(socks.port), 'SendDomainToProxy': False}],
                'ProxyRules': [{'ProcessName': '*', 'TargetHosts': '*', 'TargetPorts': '*', 'TargetDomains': '*',
                                'Protocol': 'BOTH', 'Action': 'DIRECT', 'IsEnabled': True}]}))
            setup = (profile, socks.port)
            for mode in ('command', 'eof', 'kill'):
                worker = Worker(component, setup, handle)
                worker.wait('ready')
                query(prefix + '-' + mode + '-udp.test.')
                query(prefix + '-' + mode + '-tcp.test.', tcp=True)
                raw_probe(direct, prefix, 'live-' + mode)
                wait_forwarded(direct, 'live-' + mode)
                if mode == 'command':
                    load = ProbeLoad(prefix)
                    assert load.ready.wait(3) and load.error is None
                started = time.monotonic()
                if mode == 'command':
                    worker.send('stop')
                elif mode == 'eof':
                    worker.child.stdin.close()
                else:
                    worker.child.kill()
                exit_code = worker.child.wait(12)
                if mode != 'kill':
                    assert exit_code == 0, 'Graceful native Stop failed: ' + ' | '.join(worker.lines)
                stop_ms[mode] = round((time.monotonic() - started) * 1000)
                if load:
                    load.stop()
                    load = None
                worker.close()
                worker = None
                assert_held(dns, direct, prefix, 'held-' + mode, queue_ms.value)
                checks.append('cli-' + mode + ('-under-load' if mode == 'command' else ''))

            worker = Worker(component, setup, handle)
            worker.close()  # Kill before waiting for READY; the keeper must remain.
            worker = None
            assert_held(dns, direct, prefix, 'startup-crash', queue_ms.value)
            checks.append('cli-startup-crash')

            for label, payload in [('zero', b'0\n'), ('sign', b'-1\n'), ('overflow', b'18446744073709551616\n'), ('missing', b'')]:
                worker = Worker(component, setup, handle, malformed=payload)
                assert worker.child.wait(12) != 0, 'Invalid transfer fell back to standalone capture'
                worker.close()
                worker = None
            assert_held(dns, direct, prefix, 'invalid-transfer', queue_ms.value)
            checks.append('invalid-transfer-no-fallback')

            worker = Worker(component, setup, handle, withhold=True)
            assert worker.child.wait(15) != 0, 'Unresponsive launcher had no startup deadline'
            worker.close()
            worker = None
            assert_held(dns, direct, prefix, 'transfer-timeout', queue_ms.value)
            checks.append('transfer-timeout-no-fallback')

            worker = Worker(component, setup, handle, library=True)
            for cycle in range(5):
                worker.wait('ready')
                if live_tcp:
                    # The old NAT table was discarded. Teardown must not escape
                    # directly merely because its original mapping is now gone.
                    live_tcp.close()
                    live_tcp = None
                query(prefix + f'-same-process-{cycle}-udp.test.')
                query(prefix + f'-same-process-{cycle}-tcp.test.', tcp=True)
                live_tcp = tcp_session(prefix + f'-retained-session-{cycle}.test.')
                worker.send('stop')
                worker.wait('stopped')
                assert_held(dns, direct, prefix, f'same-process-held-{cycle}', queue_ms.value)
                if cycle < 4:
                    worker.send('start')
            worker.child.stdin.close()
            assert worker.child.wait(5) == 0
            handle_counts = worker.handle_counts[:]
            assert len(handle_counts) == 5
            assert handle_counts[-1] <= handle_counts[0] + 2, 'Native handles accumulated over restarts: ' + str(handle_counts)
            worker.close()
            worker = None
            live_tcp.close()
            live_tcp = None
            checks.extend(['dll-invalid-handle-rejection', 'dll-same-process-restart', 'tcp-teardown-after-restart'])

        protected = dns.count
        assert protected == 0 and not dns.error
        assert api.dll.WinDivertClose(handle)
        handle = None
        raw_probe(dns, prefix, 'released-dns', 53)
        wait_forwarded(dns, 'released-dns')
        raw_probe(direct, prefix, 'released-direct')
        wait_forwarded(direct, 'released-direct')
        return {'status': 'PASS', 'scenarios': checks + ['last-handle-release'],
                'direct_dns_while_held': protected, 'queue_time_ms': queue_ms.value, 'stop_ms': stop_ms,
                'native_handle_counts_after_stop': handle_counts,
                'scope': 'actual native CLI/DLL on one keeper capture context, synthetic DNS and relay tuples; no SSH, service, production per-app policy or keeper-crash guarantee'}
    finally:
        if load:
            load.close()
        if worker:
            worker.close()
        if live_tcp:
            live_tcp.close()
        if handle:
            api.dll.WinDivertClose(handle)
        if socks:
            socks.stop()
        dns.stop()
        direct.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--component', type=Path, required=True)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--native-worker', action='store_true')
    parser.add_argument('--socks-port', type=int)
    args = parser.parse_args()
    if os.name != 'nt':
        raise SystemExit('Windows required')
    if args.native_worker:
        native_worker(args.component.resolve(), args.socks_port)
    else:
        result = {'status': 'FAIL'}
        try:
            result = run(args.component.resolve())
        except BaseException as error:
            result['reason'] = str(error)
            raise
        finally:
            print(json.dumps(result), flush=True)
            if args.output:
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(json.dumps(result, indent=2) + '\n')
