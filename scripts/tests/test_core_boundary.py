import importlib.util
from pathlib import Path
import tempfile
import unittest

spec=importlib.util.spec_from_file_location('core_boundary',Path(__file__).resolve().parents[1]/'check-core-boundary.py')
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)

class CoreBoundary(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup)
        self.root=Path(self.temp.name)
        for name in ('tunnel-core','src-tauri','support'):(self.root/name/'src').mkdir(parents=True)
        (self.root/'tunnel-core/Cargo.toml').write_text('[package]\nname="core"\n[dependencies]\nsupport={path="../support"}\n')
        (self.root/'support/Cargo.toml').write_text('[package]\nname="support"\n')
        (self.root/'src-tauri/Cargo.toml').write_text('[dependencies]\nsecret-tunnel-core={path="../tunnel-core"}\n')
    def test_internal_modules_and_shared_rust_dependency_are_allowed(self):
        (self.root/'tunnel-core/src/lib.rs').write_text('#[path="engine.rs"] mod engine;')
        self.assertEqual(module.errors(self.root),[])
    def test_desktop_source_import_is_rejected(self):
        (self.root/'tunnel-core/src/lib.rs').write_text('#[path="../../src-tauri/src/engine.rs"] mod engine;')
        self.assertTrue(module.errors(self.root))
    def test_sources_are_read_as_utf8_independent_of_system_locale(self):
        source=self.root/'tunnel-core/src/lib.rs'
        source.write_bytes('// Кириллица: Ё русский текст\n'.encode('utf-8'))
        from unittest.mock import patch
        original=Path.read_text
        def explicit_encoding(path,*args,**kwargs):
            self.assertEqual(kwargs.get('encoding'),'utf-8')
            return original(path,*args,**kwargs)
        with patch.object(Path,'read_text',explicit_encoding):
            self.assertEqual(module.errors(self.root),[])
    def test_literal_include_cannot_hide_a_desktop_source_dependency(self):
        (self.root/'tunnel-core/src/lib.rs').write_text('include!("../../src-tauri/src/engine.rs");')
        self.assertTrue(module.errors(self.root))
    def test_transitive_ui_dependency_is_rejected_even_when_renamed(self):
        (self.root/'support/Cargo.toml').write_text('[dependencies]\nui={package="tauri",version="2"}\n')
        self.assertTrue(module.errors(self.root))
    def test_desktop_cannot_recompile_core_as_a_module(self):
        (self.root/'src-tauri/src/lib.rs').write_text('#[path="../../tunnel-core/src/engine.rs"] mod engine;')
        self.assertTrue(module.errors(self.root))
    def test_dependency_on_desktop_package_is_rejected(self):
        (self.root/'support/Cargo.toml').write_text('[dependencies]\nlegacy={path="../src-tauri"}\n')
        self.assertTrue(module.errors(self.root))
