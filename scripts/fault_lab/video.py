"""Segmented download probe. Run serve on the SSH exit, fetch via the client's SOCKS5."""
import argparse
import asyncio
import json
import math
import socket
import time

LOOP = '127.0.0.1'
BLOCK = b'V' * 65536
MAX_SIZE = 64 * 1024 * 1024


async def serve_track(reader, writer):
    """Fixed-length synthetic segments. Only the local exit can reach this fixture."""
    try:
        while True:
            size = int.from_bytes(await asyncio.wait_for(reader.readexactly(4), 30), 'big')
            if not 0 < size <= MAX_SIZE:
                return
            while size:
                part = BLOCK[:size]
                writer.write(part)
                await writer.drain()
                size -= len(part)
    except (asyncio.IncompleteReadError, ConnectionError, asyncio.TimeoutError):
        pass
    finally:
        writer.close()


async def handshake(proxy, target, *, associate=False):
    reader, writer = await asyncio.open_connection(LOOP, proxy)
    try:
        writer.write(b'\x05\x01\x00')
        if await reader.readexactly(2) != b'\x05\x00':
            raise ConnectionError('SOCKS5 authentication rejected')
        writer.write(bytes((5, 3 if associate else 1, 0, 1, 127, 0, 0, 1)) + target.to_bytes(2, 'big'))
        header = await reader.readexactly(4)
        if header[:3] != b'\x05\x00\x00':
            raise ConnectionError(f'SOCKS5 request failed ({header[1]})')
        if header[3] == 3:
            length = (await reader.readexactly(1))[0]
        elif header[3] in (1, 4):
            length = 4 if header[3] == 1 else 16
        else:
            raise ConnectionError('Invalid SOCKS5 address')
        bound = await reader.readexactly(length + 2)
        return reader, writer, int.from_bytes(bound[-2:], 'big')
    except BaseException:
        writer.close()
        raise


async def connect(proxy, target):
    reader, writer, _ = await handshake(proxy, target)
    return reader, writer


class Echo(asyncio.DatagramProtocol):
    def connection_made(self, transport):
        self.transport = transport

    def datagram_received(self, data, addr):
        if len(data) == 96 and data.startswith(b'STV1'):
            self.transport.sendto(data, addr)


async def udp_series(proxy, target, count=60, interval=0.125):
    """Use a fixed observation window independent of video completion and reply times."""
    loop = asyncio.get_running_loop()
    _, control, relay = await handshake(proxy, 0, associate=True)
    prefix = bytes((0, 0, 0, 1, 127, 0, 0, 1)) + target.to_bytes(2, 'big')
    marker = b'STV1' + bytes(88)
    sent = []
    times = [None] * count
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.setblocking(False)
            sock.connect((LOOP, relay))

            async def receive():
                while True:
                    data = await loop.sock_recv(sock, 2048)
                    now = loop.time()
                    if len(data) != 106 or data[:-4] != prefix + marker:
                        raise ValueError('Invalid UDP echo')
                    index = int.from_bytes(data[-4:], 'big')
                    if index >= len(sent) or times[index] is not None:
                        raise ValueError('Unknown or duplicate UDP echo')
                    times[index] = round((now - sent[index]) * 1000)
                    if None not in times:
                        return

            receiver = asyncio.create_task(receive())
            try:
                start = loop.time()
                for index in range(count):
                    await asyncio.sleep(max(0, start + interval * index - loop.time()))
                    sent.append(loop.time())
                    await loop.sock_sendall(sock, prefix + marker + index.to_bytes(4, 'big'))
                await asyncio.wait_for(receiver, 2)
            except asyncio.TimeoutError as error:
                raise TimeoutError(f'Missing UDP replies: {times.count(None)}') from error
            finally:
                receiver.cancel()
                await asyncio.gather(receiver, return_exceptions=True)
    finally:
        control.close()
    return times


async def segment(track, size):
    reader, writer = track
    started = last = time.monotonic()
    writer.write(size.to_bytes(4, 'big'))
    await writer.drain()
    first = gap = 0
    left = size
    while left:
        data = await reader.read(min(left, len(BLOCK)))
        now = time.monotonic()
        if not data:
            raise ConnectionError(f'Truncated segment, {left} bytes missing')
        if data != BLOCK[:len(data)]:
            raise ValueError('Invalid segment payload')
        if left == size:
            first = now - started
        else:
            gap = max(gap, now - last)
        left -= len(data)
        last = now
    return dict(first_ms=round(first*1000), gap_ms=round(gap*1000), total_ms=round((last-started)*1000))


def playback(buffer, elapsed, duration):
    """Whole segments become playable after both tracks arrive. Startup is separate."""
    late = max(0, elapsed - buffer)
    return max(0, buffer - elapsed) + duration, late


async def measure(proxy, target, size, duration, pause, count, audio=32768):
    tracks = []
    rows = []
    try:
        tracks.append(await connect(proxy, target))
        if audio:
            tracks.append(await connect(proxy, target))
        for index in range(count):
            if index:
                await asyncio.sleep(pause)
            start = time.monotonic()
            parts = await asyncio.gather(*(segment(track, n) for track, n in zip(tracks, (size, audio))))
            finish = time.monotonic()
            if index:
                buffer, late = playback(buffer, finish - previous, duration)
            else:
                buffer, late = duration, 0
            previous = finish
            rows.append(dict(**parts[0], audio_ms=parts[1]['total_ms'] if audio else None,
                             ready_ms=round((finish-start)*1000), stall_ms=round(late*1000),
                             buffer_ms=round(buffer*1000)))
        return rows
    finally:
        for _, writer in tracks:
            writer.close()


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='mode', required=True)
    serve = sub.add_parser('serve')
    serve.add_argument('--port', type=int, default=0)
    serve.add_argument('--udp', action='store_true')
    fetch = sub.add_parser('fetch')
    fetch.add_argument('--udp-proxy', type=int, help='Also send 60 UDP echoes via this local SOCKS5 port')
    fetch.add_argument('--proxy', type=int, required=True)
    fetch.add_argument('--target', type=int, required=True)
    fetch.add_argument('--size', type=int, default=4*1024*1024)
    fetch.add_argument('--audio', type=int, default=32768)
    fetch.add_argument('--duration', type=float, default=2.5)
    fetch.add_argument('--pause', type=float, default=1.4)
    fetch.add_argument('--count', type=int, default=3)
    args = parser.parse_args()
    if args.mode == 'serve':
        async with await asyncio.start_server(serve_track, LOOP, args.port) as server:
            port = server.sockets[0].getsockname()[1]
            udp = None
            if args.udp:
                udp, _ = await asyncio.get_running_loop().create_datagram_endpoint(Echo, local_addr=(LOOP, port))
            try:
                print(port, flush=True)
                await server.serve_forever()
            finally:
                if udp:
                    udp.close()
    else:
        if not (1 <= args.size <= MAX_SIZE and 0 <= args.audio <= MAX_SIZE and 1 <= args.count <= 30
                and 0 < args.duration <= 60 and 0 <= args.pause <= 20
                and 0 < args.proxy <= 65535 and 0 < args.target <= 65535):
            parser.error('Invalid size, count, time or port')
        if args.udp_proxy is not None and not 0 < args.udp_proxy <= 65535:
            parser.error('Invalid UDP proxy port')
        probe = measure(args.proxy, args.target, args.size, args.duration, args.pause, args.count, args.audio)
        if args.udp_proxy:
            video, times = await asyncio.wait_for(asyncio.gather(probe, udp_series(args.udp_proxy, args.target)), 60)
            rows = dict(rows=video, udp_ms=times, udp_p95_ms=sorted(times)[math.ceil(.95 * len(times)) - 1])
        else:
            rows = await asyncio.wait_for(probe, 60)
        print(json.dumps(rows))


if __name__ == '__main__':
    asyncio.run(main())
