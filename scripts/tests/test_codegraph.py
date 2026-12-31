"""Offline cache correctness; no model, compiler, network or production settings."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('codegraph', ROOT/'scripts/codegraph.py')
graph = importlib.util.module_from_spec(spec)
spec.loader.exec_module(graph)


class GraphCache(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        subprocess.run(['git','init','-q'],cwd=self.root,check=True)
        (self.root/'.gitignore').write_text('.codegraph/\nprivate.rs\n',encoding='utf-8')
        (self.root/'lib.rs').write_text('fn first() {}',encoding='utf-8')
        self.cache = self.root/'.codegraph'; self.cache.mkdir()
        self.file = self.cache/'graphify-out/graph.json'; self.file.parent.mkdir()
        self.file.write_text('{"nodes":[],"edges":[]}',encoding='utf-8')
        self.manifest = self.cache/'inputs.json'
        self.context = patch.multiple(graph, ROOT=self.root, CACHE=self.cache, GRAPH=self.file, MANIFEST=self.manifest)
        self.context.start(); self.addCleanup(self.context.stop)

    def mark_current(self):
        self.manifest.write_text(json.dumps({'schema':1,'root':str(self.root),'inputs':graph.inputs()}),encoding='utf-8')

    def test_same_size_edit_with_restored_mtime_is_stale(self):
        self.mark_current(); self.assertTrue(graph.status()['fresh'])
        path = self.root/'lib.rs'; stat = path.stat()
        path.write_text('fn other() {}',encoding='utf-8')
        os.utime(path,ns=(stat.st_atime_ns,stat.st_mtime_ns))
        self.assertFalse(graph.status()['fresh'])
        self.assertIn('lib.rs',graph.status()['changed_sample'])

    def test_add_delete_and_rename_invalidate_index(self):
        self.mark_current()
        (self.root/'added.ts').write_text('export function added() {}',encoding='utf-8')
        self.assertFalse(graph.status()['fresh'])
        self.mark_current(); (self.root/'lib.rs').rename(self.root/'new.rs')
        self.assertEqual(graph.status()['changed_sample'],['lib.rs','new.rs'])

    def test_html_or_other_indexable_input_is_not_missed_by_an_extension_list(self):
        self.mark_current()
        (self.root/'view.html').write_text('<button>test</button>', encoding='utf-8')
        self.assertIn('view.html', graph.status()['changed_sample'])

    def test_failed_forced_rebuild_invalidates_previously_fresh_receipt(self):
        self.mark_current()
        with patch.object(graph,'command',return_value=['fixture']), patch.object(graph.subprocess,'run') as run:
            run.return_value.returncode=1
            with self.assertRaises(ValueError): graph.ensure_graph(force=True)
        self.assertFalse(graph.status()['fresh'])

    def test_rules_and_lock_changes_invalidate_index(self):
        self.mark_current()
        (self.root/'.graphifyignore').write_text('generated/**\n',encoding='utf-8')
        self.assertFalse(graph.status()['fresh'])
        self.mark_current(); self.file.unlink()
        self.assertFalse(graph.status()['fresh'])

    def test_cache_private_files_and_skill_copies_are_excluded(self):
        (self.root/'private.rs').write_text('private fixture',encoding='utf-8')
        for name in ['target/generated.rs','.agents/skills/example/code.rs','.venv/script.py']:
            path=self.root/name; path.parent.mkdir(parents=True,exist_ok=True); path.write_text('ignored',encoding='utf-8')
        paths=graph.inputs()
        self.assertIn('lib.rs',paths)
        for name in ['private.rs','target/generated.rs','.agents/skills/example/code.rs','.venv/script.py']:
            self.assertNotIn(name,paths)

    def test_lock_rejects_parallel_builder_and_releases_after_failure(self):
        with self.assertRaisesRegex(RuntimeError,'fixture'):
            with graph.build_lock():
                with self.assertRaises(ValueError):
                    with graph.build_lock(): pass
                raise RuntimeError('fixture')
        with graph.build_lock(): pass

    def test_output_is_hard_capped_with_explicit_notice(self):
        output=graph.bounded('first\n'+'x'*50000)
        self.assertLessEqual(len(output),5000)
        self.assertIn('Output capped',output)
        self.assertNotIn('Output capped',graph.bounded('small'))

    def test_invalid_queries_cannot_turn_into_cli_options(self):
        for query in ['', '--help', 'x'*1001]:
            with self.assertRaises(ValueError): graph.query(query)

    def test_failed_build_does_not_mark_old_graph_current(self):
        with patch.object(graph,'command',return_value=['fixture']), patch.object(graph.subprocess,'run') as run:
            run.return_value.returncode=1
            with self.assertRaisesRegex(ValueError,'build failed'): graph.ensure_graph()
        self.assertFalse(graph.status()['fresh'])
        self.assertFalse(self.manifest.exists())


    def test_reuse_needs_exact_inputs_and_intact_graph(self):
        import hashlib
        other = self.root/'sibling'
        directory = other/'.codegraph'
        (directory/'graphify-out').mkdir(parents=True)
        snapshot = graph.inputs()
        data = self.file.read_bytes()
        dest = directory/'graphify-out/graph.json'
        dest.write_bytes(data)
        receipt = dict(schema=1, root=str(other.resolve()), inputs=snapshot, build={},
                       digest=hashlib.sha256(data).hexdigest())
        (directory/'inputs.json').write_text(json.dumps(receipt), encoding='utf-8')
        listing = ('worktree ' + str(other) + '\0').encode()
        with patch.object(graph.subprocess, 'check_output', return_value=listing), patch.object(graph, 'inputs', return_value=snapshot):
            self.assertIsNone(graph.sibling_graph({}))
            graph.ensure_graph()
            self.assertTrue(graph.status()['fresh'])
            self.assertTrue(graph.status()['last_build']['reused'])
            dest.write_bytes(data+b' ')
            self.assertIsNone(graph.sibling_graph(snapshot))
            self.file.write_bytes(data+b' ')
            self.assertFalse(graph.status()['fresh'])

    def test_offline_build_and_no_work_on_second_request(self):
        def fake_build(*args, **kwargs):
            self.assertEqual(kwargs['env']['UV_OFFLINE'], '1')
            return subprocess.CompletedProcess(args, 0)
        with patch.object(graph, 'sibling_graph', return_value=None), patch.object(graph,'command',return_value=['fixture']), patch.object(graph,'inputs',return_value={'file':'v1'}), patch.object(graph.subprocess,'run',side_effect=fake_build) as run:
            graph.ensure_graph(offline=True)
            graph.ensure_graph(offline=True)
            self.assertEqual(run.call_count, 1)


if __name__ == '__main__': unittest.main()
