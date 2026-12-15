"""Exercise the two real stdio tools, bounded output and invalid-query rejection."""
import asyncio
import json
from pathlib import Path
import shutil
import importlib.util
import time
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

ROOT = Path(__file__).resolve().parents[2]


async def run():
    start = time.monotonic()
    params = StdioServerParameters(command=shutil.which('uv'), args=[
        'run', '--project', str(ROOT/'tools/graph'), '--frozen', 'python', str(ROOT/'tools/graph/server.py')],
        cwd=str(ROOT), env={'OTEL_SDK_DISABLED':'true'})
    async with stdio_client(params) as streams:
        async with ClientSession(*streams, read_timeout_seconds=360) as session:
            await session.initialize()
            tools = (await session.list_tools()).tools
            names = sorted(t.name for t in tools)
            assert names == ['code_context','graph_status'], names
            response = await session.call_tool('code_context', {'question':'stream-mux DnsPolicy', 'budget':700})
            text = '\n'.join(c.text for c in response.content if c.type == 'text')
            assert not response.is_error and 'stream-mux/src/dns.rs' in text, text
            assert len(text) <= 5000, len(text)
            state = await session.call_tool('graph_status', {})
            state_text = '\n'.join(c.text for c in state.content if c.type == 'text')
            status = json.loads(state_text)
            assert status['fresh'], status
            invalid = await session.call_tool('code_context', {'question':'--not-a-command'})
            assert invalid.is_error, invalid
            probe = ROOT/'tools/graph/st_graph_freshness_probe.rs'
            assert not probe.exists(), 'Refusing to overwrite an existing probe'
            body = 'fn st_graph_freshness_probe() {}\n'
            try:
                probe.write_text(body, encoding='utf-8')
                fresh = await session.call_tool('code_context', {'question':'st_graph_freshness_probe', 'budget':500})
                fresh_text = '\n'.join(c.text for c in fresh.content if c.type == 'text')
                assert not fresh.is_error and 'st_graph_freshness_probe.rs' in fresh_text, fresh_text
            finally:
                if probe.exists() and probe.read_text(encoding='utf-8') == body:
                    probe.unlink()
            await session.call_tool('code_context', {'question':'DnsPolicy stream-mux'})
            snapshot=json.loads((ROOT/'.codegraph/graphify-out/graph.json').read_text(encoding='utf-8'))
            assert not any(n.get('source_file','').endswith('st_graph_freshness_probe.rs') for n in snapshot['nodes'])
            print(json.dumps({'status':'PASS','tools':names,'context_bytes':len(text.encode()),'catalog_bytes':sum(len(t.model_dump_json()) for t in tools),'freshness_add_delete':'PASS',
                              'seconds':round(time.monotonic()-start,3), 'graph':status['last_build']}, indent=2))


if __name__ == '__main__':
    asyncio.run(asyncio.wait_for(run(), 400))
