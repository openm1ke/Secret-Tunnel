"""Disposable, loopback-only peer for the opt-in embedded SSH benchmark."""
import os
import signal
import socket
import socketserver
import struct
import sys
import threading

signal.alarm(240)
key = os.urandom(16)
block = os.urandom(65536)


class Peer(socketserver.BaseRequestHandler):
    def handle(self):
        conn = self.request
        conn.settimeout(8)
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        try:
            if conn.recv(16, socket.MSG_WAITALL) != key:
                return
            mode = conn.recv(1)
            if mode == b"P":
                while data := conn.recv(32):
                    conn.sendall(data)
            elif mode == b"D":
                for _ in range(512):
                    conn.sendall(block)
            elif mode == b"U":
                n = 0
                chunk = 256 * 1024
                while n < 32 * 1024**2:
                    data = conn.recv(min(65536, chunk - n % chunk))
                    if not data:
                        break
                    n += len(data)
                    if n % chunk == 0:
                        conn.sendall(struct.pack(">Q", n))
        except OSError:
            pass


with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Peer) as server:
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    sys.stdout.buffer.write(struct.pack(">H", server.server_address[1]) + key)
    sys.stdout.buffer.flush()
    sys.stdin.buffer.read(1)
    server.shutdown()
