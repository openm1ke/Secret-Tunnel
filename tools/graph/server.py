"""Only a bounded code context and freshness status; no shell or source editing."""
import importlib.util
import os
import subprocess
from pathlib import Path
os.environ["OTEL_SDK_DISABLED"] = "true"
from mcp.server.mcpserver import MCPServer
from mcp.server.mcpserver.exceptions import ToolError

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('codegraph', ROOT/'scripts/codegraph.py')
graph = importlib.util.module_from_spec(spec)
spec.loader.exec_module(graph)
server = MCPServer('secret-tunnel-graph')


@server.tool()
def code_context(question: str, budget: int = 800) -> str:
    """Find code symbols and neighboring AST relationships. Refreshes stale local cache.

    Ask a narrow question with a symbol or file. Output is capped at 5000 characters.
    Edges are parser evidence/inferences, not compiler-verified cross-language calls.
    """
    try:
        return graph.query(question, budget)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise ToolError(str(error)) from error


@server.tool()
def graph_status() -> dict:
    """Return freshness, index counts and parser warnings without reading whole source files."""
    return graph.status()


if __name__ == '__main__':
    server.run(transport='stdio')
