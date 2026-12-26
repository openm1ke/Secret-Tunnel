"""Bounded echo/DNS observer for explicitly provisioned test destinations."""

import argparse
import hashlib
import ipaddress
import json
import re
import socket
import socketserver
import struct
import threading
import time


def response(payload, dns, prefix):
    if dns:
        if (
            len(payload) < 41
            or payload[2:12] != b"\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00"
        ):
            return None
        size = payload[12]
        token = payload[13 : 13 + size]
        if payload[13 + size :] != b"\x07invalid\x00\x00\x01\x00\x01":
            return None
    else:
        token = payload
    if not re.fullmatch(rb"[a-f0-9]{24}", token) or not token.startswith(
        prefix.encode()
    ):
        return None
    if dns:
        data = payload[:2] + b"\x81\x83" + payload[4:6] + b"\x00" * 6 + payload[12:]
    else:
        data = payload
    return token.decode(), data


def exact(stream, count):
    data = bytearray()
    while len(data) < count:
        block = stream.read(count - len(data))
        if not block:
            raise OSError("truncated test message")
        data.extend(block)
    return bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ipv4", required=True)
    parser.add_argument("--ipv6", required=True)
    parser.add_argument("--prefix", required=True)
    parser.add_argument("--log", required=True)
    args = parser.parse_args()
    if not re.fullmatch("[a-f0-9]{12}", args.prefix):
        parser.error("invalid prefix")
    addresses = [
        str(ipaddress.IPv4Address(args.ipv4)),
        str(ipaddress.IPv6Address(args.ipv6)),
    ]
    lock = threading.Lock()
    semaphore = threading.BoundedSemaphore(32)

    class Handler(socketserver.BaseRequestHandler):
        def handle(self):
            if not semaphore.acquire(blocking=False):
                return
            try:
                dns = self.server.server_address[1] == 53
                udp = isinstance(self.request, tuple)
                if udp:
                    payload, stream = self.request
                else:
                    stream = self.request
                    stream.settimeout(1)
                    stream = stream.makefile("rwb", buffering=0)
                    size = struct.unpack("!H", exact(stream, 2))[0] if dns else 24
                    if size > 512:
                        return
                    payload = exact(stream, size)
                value = response(payload, dns, args.prefix)
                if value is None:
                    return
                token, data = value
                source = ipaddress.ip_address(self.client_address[0])
                source_hash = hashlib.sha256(
                    (args.prefix + str(source)).encode()
                ).hexdigest()
                row = {
                    "token": token,
                    "protocol": "dns" if dns else "echo",
                    "transport": "udp" if udp else "tcp",
                    "family": source.version,
                    "source_id": source_hash,
                    "at_ms": time.time_ns() // 1_000_000,
                }
                with lock, open(args.log, "a") as out:
                    print(json.dumps(row), file=out)
                if udp:
                    stream.sendto(data, self.client_address)
                else:
                    self.request.sendall(
                        (struct.pack("!H", len(data)) if dns else b"") + data
                    )
            except (OSError, ValueError, struct.error):
                pass
            finally:
                semaphore.release()

    servers = []
    try:
        for host in addresses:
            for dns in (False, True):
                for udp in (False, True):
                    base = (
                        socketserver.ThreadingUDPServer
                        if udp
                        else socketserver.ThreadingTCPServer
                    )

                    class Server(base):
                        address_family = (
                            socket.AF_INET6 if ":" in host else socket.AF_INET
                        )
                        daemon_threads = True
                        allow_reuse_address = True

                        def server_bind(self):
                            if self.address_family == socket.AF_INET6:
                                self.socket.setsockopt(
                                    socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1
                                )
                            super().server_bind()

                    server = Server((host, 53 if dns else 32010), Handler)
                    servers.append(server)
                    threading.Thread(target=server.serve_forever, daemon=True).start()
        print("ready", flush=True)
        threading.Event().wait()
    finally:
        for server in servers:
            server.server_close()


if __name__ == "__main__":
    main()
