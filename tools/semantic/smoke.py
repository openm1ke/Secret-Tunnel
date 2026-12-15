"""Real stdio MCP smoke; use the same invocation the coding client will use."""
import asyncio
import importlib.util
import json
from pathlib import Path
import time
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('semantic', ROOT/'scripts/semantic.py')
semantic = importlib.util.module_from_spec(spec)
spec.loader.exec_module(semantic)


async def run():
    command, *args = semantic.server_command()
    start = time.monotonic()
    async with stdio_client(StdioServerParameters(command=command, args=args, cwd=str(ROOT), env=semantic.server_env())) as streams:
        async with ClientSession(*streams, read_timeout_seconds=150) as session:
            await session.initialize()
            tools = (await session.list_tools()).tools
            names = sorted(t.name for t in tools)
            expected = ['find_referencing_symbols', 'find_symbol', 'get_symbols_overview']
            assert names == expected, f'Unexpected tool surface: {names}'
            results = []
            for path, name, reference_name in [
                ('udp-agent/src/dns.rs', 'lookup', 'lookup'),
                ('src/hooks/useProfileEditors.ts', 'useProfileEditors', 'useProfileEditors'),
            ]:
                result = await session.call_tool('find_symbol', {
                    'name_path_pattern': name, 'relative_path': path,
                    'include_body': False, 'substring_matching': True, 'max_answer_chars': 6000,
                })
                text = '\n'.join(c.text for c in result.content if c.type == 'text')
                if result.is_error or reference_name not in text:
                    overview = await session.call_tool('get_symbols_overview', {'relative_path': path, 'depth': 1, 'max_answer_chars': 8000})
                    raise AssertionError((path, text, str(overview.content)))
                parsed = json.loads(text)
                assert isinstance(parsed, list) and parsed, (path, text)
                symbol = parsed[0]
                # Serena's reference lookup takes the definition's identifier location.
                reference = await session.call_tool('find_referencing_symbols', {
                    'name_path': symbol['name_path'], 'relative_path': path,
                    'max_answer_chars': 10000,
                })
                references = '\n'.join(c.text for c in reference.content if c.type == 'text')
                assert not reference.is_error, references
                assert references not in ('[]', '{}', ''), (path, references)
                results.append({'path': path, 'symbol': symbol['name_path'],
                                'definition_bytes': len(text.encode()), 'references_bytes': len(references.encode())})
            print(json.dumps({'status': 'PASS', 'tools': names, 'checks': results, 'catalog_bytes': sum(len(t.model_dump_json()) for t in tools),
                              'seconds': round(time.monotonic()-start, 2)}, indent=2))


if __name__ == '__main__':
    asyncio.run(asyncio.wait_for(run(), timeout=240))
