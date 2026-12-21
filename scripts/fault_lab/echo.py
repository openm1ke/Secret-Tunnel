"""Loopback-only echo destination inside the disposable Linux guest."""
import asyncio


async def echo(reader, writer):
    try:
        writer.write(await asyncio.wait_for(reader.readexactly(24), 3))
        await writer.drain()
    finally:
        writer.close()


class Datagram(asyncio.DatagramProtocol):
    def connection_made(self, transport):
        self.transport = transport

    def datagram_received(self, data, addr):
        if len(data) == 24:
            self.transport.sendto(data, addr)


async def main():
    address = ("127.0.0.1", 32010)
    await asyncio.get_running_loop().create_datagram_endpoint(Datagram, local_addr=address)
    async with await asyncio.start_server(echo, *address) as server:
        print("STLAB_ECHO_READY", flush=True)
        await server.serve_forever()


asyncio.run(main())
