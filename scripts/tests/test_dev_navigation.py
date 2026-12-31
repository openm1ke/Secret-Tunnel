"""Offline navigation regressions: no application/runtime/network fixtures."""
import contextlib
import copy
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('dev_navigation', ROOT / 'scripts/dev.py')
dev = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = dev
spec.loader.exec_module(dev)


class Symbols(unittest.TestCase):
    def test_rust_comments_strings_raw_strings_lifetimes_and_impl_methods(self):
        source = '''// fn bogus() {}
/* fn bogus2() {} /* nested */ */
const TEXT: &str = r###"fn bogus3() { \"hi\" }"###;
impl Resolver {
    pub async fn lookup<'a>(&self, name: &'a str) { let _ = "fn bogus4() {}"; }
    fn cancel(&self) {}
}
'''
        symbols = dev.extract('src/lib.rs', source)
        self.assertEqual([s.qualified for s in symbols], ['Resolver.lookup', 'Resolver.cancel'])
        self.assertEqual(symbols[0].line, 5)

    def test_python_uses_ast_and_keeps_owner(self):
        symbols = dev.extract('a.py', 's="def fake(): pass"\nclass Queue:\n async def send(self):\n  pass\n')
        self.assertEqual([s.qualified for s in symbols], ['Queue', 'Queue.send'])

    def test_typescript_kotlin_and_swift(self):
        cases = {
            'a.tsx': 'export function Panel({name}: Props) { return "function fake() {}"; }\nconst callback = async (x) => x;',
            'a.kt': 'internal fun validate() {}\nclass Store { fun save() {} }',
            'a.swift': 'struct Policy { func json() {} }',
        }
        expected = [['Panel', 'callback'], ['validate', 'Store', 'Store.save'], ['Policy', 'Policy.json']]
        for (path, source), names in zip(cases.items(), expected):
            self.assertEqual([s.qualified for s in dev.extract(path, source)], names)

    def test_mask_preserves_offsets_and_newlines(self):
        source = '"ignored\ntext" /* nested /* comment */ done */ fn real() {}'
        masked = dev.masked(source, '.rs')
        self.assertEqual(len(source), len(masked))
        self.assertEqual([i for i,c in enumerate(source) if c=='\n'], [i for i,c in enumerate(masked) if c=='\n'])
        self.assertEqual(dev.extract('a.rs', source)[0].name, 'real')


class Coverage(unittest.TestCase):
    def setUp(self):
        self.catalog = json.loads(dev.CATALOG.read_text(encoding='utf-8'))

    def test_dns_requires_agent_mobile_and_ui_checks(self):
        selected, unknown = dev.selected_checks(self.catalog, ['udp-agent/src/dns.rs'])
        self.assertIn('agent', selected)
        self.assertIn('android', selected)
        self.assertIn('ios', selected)
        self.assertFalse(unknown)

    def test_shared_source_requires_core_not_just_desktop(self):
        selected, _ = dev.selected_checks(self.catalog, ['tunnel-core/src/embedded_ssh.rs'])
        self.assertIn('core', selected)
        self.assertIn('desktop', selected)

    def test_prose_only_does_not_request_rust_builds(self):
        selected, unknown = dev.selected_checks(self.catalog, ['android/AGENTS.md', 'docs/architecture/note.md'])
        self.assertEqual(selected, ['navigation'])
        self.assertFalse(unknown)

    def test_unknown_changes_are_explicit_and_never_report_success(self):
        selected, unknown = dev.selected_checks(self.catalog, ['brand-new-engine/main.go'])
        self.assertEqual(unknown, ['brand-new-engine/main.go'])
        self.assertEqual(selected, ['navigation'])

    def test_map_drift_is_detected(self):
        repo = dev.Repository()
        with self.assertRaisesRegex(ValueError, 'Missing declaration'):
            repo.anchor('src/DnsSettings.tsx#no_such_function')
        self.assertIn(':', repo.anchor('udp-agent/src/dns.rs#Resolver.lookup'))

    def test_read_cannot_escape_repository_or_read_ignored_private_file(self):
        repo = dev.Repository()
        for path in ['/etc/passwd', '../secret.rs', 'src-tauri/target/private.rs']:
            with self.assertRaises(ValueError): repo.source(path)

    def test_bounded_output_is_explicit(self):
        text = dev.bounded('first\n' + 'x'*5000, 100)
        self.assertIn('Output capped', text)
        self.assertLessEqual(len(text), 100)
        self.assertLessEqual(len(dev.bounded('x'*5000, 100)), 100)

    def test_validate_aggregates_stale_anchors_and_unknown_checks(self):
        repo = dev.Repository()
        repo.catalog = copy.deepcopy(repo.catalog)
        repo.catalog['areas']['dns']['entry'].append('src/DnsSettings.tsx#no_such_function')
        repo.catalog['areas']['dns']['checks'].append('no_such_check')
        errors = dev.validate(repo)
        self.assertTrue(any('Missing declaration' in error for error in errors))
        self.assertTrue(any('unknown/empty check' in error for error in errors))

    def test_context_lists_inherited_local_instructions(self):
        repo = dev.Repository()
        guides = repo.guidance(repo.catalog['areas']['dns'])
        for path in ['src/AGENTS.md', 'stream-mux/AGENTS.md',
                     'udp-agent/AGENTS.md', 'android/AGENTS.md', 'ios/AGENTS.md',
                     'tunnel-core/AGENTS.md']:
            self.assertIn(path, guides)
        self.assertEqual(len(guides), len(set(guides)))

    def test_inventory_excludes_ignored_build_and_symlink_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(['git', 'init', '-q'], cwd=root, check=True)
            (root/'.gitignore').write_text('private.rs\n', encoding='utf-8')
            (root/'visible.rs').write_text('fn visible() {}', encoding='utf-8')
            (root/'private.rs').write_text('fn hidden() {}', encoding='utf-8')
            (root/'target').mkdir()
            (root/'target'/'cache.rs').write_text('fn cached() {}', encoding='utf-8')
            with patch.object(dev, 'ROOT', root):
                self.assertIn('visible.rs', dev.files())
                self.assertNotIn('private.rs', dev.files())
                self.assertNotIn('target/cache.rs', dev.files())
                try:
                    (root/'link.rs').symlink_to(root/'visible.rs')
                except OSError:
                    pass  # Windows accounts may lack symlink permission.
                else:
                    self.assertNotIn('link.rs', dev.files())

    def test_cli_feature_contexts_and_checks_are_read_only_and_bounded(self):
        for area in self.catalog['areas']:
            with self.subTest(area=area), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(dev.main(['context', area, '--max-chars', '1000']), 0)
                self.assertLessEqual(len(output.getvalue()), 1001)  # print newline
        with contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(dev.main(['checks', '--area', 'dns', '--json']), 0)
        result = json.loads(output.getvalue())
        self.assertEqual(result['paths'], [])
        self.assertIn('agent', result['checks'])
        self.assertIn('not a pass/fail', result['note'])

    def test_cli_works_outside_repository_cwd(self):
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run([sys.executable, str(ROOT/'scripts/dev.py'), 'check'],
                                    cwd=directory, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('PASS:', result.stdout)

    def test_git_changes_include_new_staged_and_deleted_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            def run(*args): return subprocess.check_output(['git', *args], cwd=root)
            run('init', '-q'); run('config', 'user.email', 'fixture@example.test'); run('config', 'user.name', 'Fixture')
            (root/'old.rs').write_text('fn old() {}\n'); run('add', '.'); run('commit', '-qm', 'fixture')
            (root/'old.rs').unlink(); (root/'new.rs').write_text('fn new() {}\n'); run('add', '-A')
            (root/'notes.md').write_text('worktree\n')
            with patch.object(dev, 'ROOT', root):
                self.assertEqual(dev.changed(None), ['new.rs', 'notes.md', 'old.rs'])
                with self.assertRaises(ValueError): dev.changed('--bad-option')


class NavigationTopics(unittest.TestCase):
    def setUp(self):
        self.repo = dev.Repository()

    def test_topics_are_reachable_and_missing_history_fails(self):
        for key in self.repo.topics:
            self.assertEqual(dev.find_topic(self.repo, key), key)
            text = dev.investigate(self.repo, key, None, full=True)
            self.assertIn('QA ', text)
            self.assertLess(len(text), 5000)
        self.repo.experiments['rate']['report'] = 'missing.md'
        self.assertIn('rate: stale experiment record', dev.validate_topics(self.repo))

    def test_localized_queries_ambiguity_and_exact_symbol(self):
        for query, key in [('задержка TCP на отдаче', 'tcp-window'), ('DeliveryRate','tcp-window'),
                           ('энергопотребление', 'idle'), ('macOS guardian', 'mac-guardian'),
                           ('UDP priority', 'udp-qos'), ('Windows guard', 'windows-guard')]:
            self.assertEqual(dev.find_topic(self.repo, query), key)
        with self.assertRaisesRegex(ValueError, 'narrower'):
            dev.find_topic(self.repo, 'TCP')
        with self.assertRaises(ValueError):
            dev.investigate(self.repo, 'nonexistent-nonsense', None)

    def test_review_detects_source_change_without_moving_anchor(self):
        topic = self.repo.topics['tcp-window']
        topic['reviewed'] = dev.fingerprint(self.repo, topic)
        self.assertFalse(dev.review(self.repo, ['tcp-window']))
        source = self.repo.source
        with patch.object(self.repo, 'source', side_effect=lambda p: source(p).replace('fn rollback(', 'fn rollback( ')):
            self.assertIn('tcp-window', dev.review(self.repo, ['tcp-window']))
            self.assertIn('REVIEW', dev.investigate(self.repo, 'tcp-window', None))

    def test_platform_scope_and_manual_scenarios(self):
        shared = dev.impact(self.repo, ['stream-mux/src/tcp_flight.rs'], None)
        self.assertIn('Linux-agent', shared['platforms'])
        self.assertIn('iOS', shared['platforms'])
        self.assertIn('tcp-window', shared['topics'])
        self.assertTrue(shared['manual'])
        ios = dev.impact(self.repo, ['ios/PacketTunnel/PacketTunnelProvider.swift'], None)
        self.assertEqual(ios['platforms'], ['iOS'])

    def test_edges_match_path_and_line_not_shared_method_name(self):
        with tempfile.TemporaryDirectory() as tmp:
            graph = Path(tmp)/'graph.json'
            nodes = [dict(id=i, label='start', source_file=p, source_location='L5')
                     for i,p in enumerate(['a.kt','b.kt','c.kt'])]
            graph.write_text(json.dumps(dict(nodes=nodes, edges=[
                dict(source=0, target=1, relation='calls'), dict(source=0, target=2, relation='calls')])))
            self.assertEqual(dev.calls(graph, {'b.kt'}, {('b.kt','L5')}), ['a.kt:L5 start → b.kt:L5 start'])
            self.assertEqual(dev.calls(graph, {'b.kt'}, {('b.kt','L4')}), [])


if __name__ == '__main__': unittest.main()
