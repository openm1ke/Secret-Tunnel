import importlib.util
from pathlib import Path
import tempfile
import tomllib
import unittest

ROOT=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('configure',ROOT/'scripts/configure-dev-tools.py')
config=importlib.util.module_from_spec(spec);spec.loader.exec_module(config)


class ToolConfiguration(unittest.TestCase):
    def test_profile_toggle_preserves_other_tables_and_array_arguments(self):
        with tempfile.TemporaryDirectory() as root:
            path=Path(root)/'config.toml'
            path.write_text('[mcp_servers.secret-tunnel-code]\nargs = ["a", "b"]\nenabled = true\n[mcp_servers.other]\ncommand = "existing"\n', encoding='utf-8')
            config.enabled(path,'secret-tunnel-code',False)
            result=tomllib.loads(path.read_text(encoding='utf-8'))
            self.assertFalse(result['mcp_servers']['secret-tunnel-code']['enabled'])
            self.assertEqual(result['mcp_servers']['secret-tunnel-code']['args'],['a','b'])
            self.assertEqual(result['mcp_servers']['other']['command'],'existing')
            config.enabled(path,'secret-tunnel-code',True)
            self.assertTrue(tomllib.loads(path.read_text())['mcp_servers']['secret-tunnel-code']['enabled'])

    def test_server_for_another_checkout_is_not_overwritten(self):
        with self.assertRaises(ValueError):
            config.ours({'args':['/another/project/server.py']},'fixture')
        config.ours({'args':[str(config.ROOT/'scripts/codegraph.py')]},'fixture')


if __name__ == '__main__': unittest.main()
