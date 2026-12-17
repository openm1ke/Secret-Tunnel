import importlib.util
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]

def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / 'scripts' / (name + '.py'))
    module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
    return module

class BindingsTests(unittest.TestCase):
    def setUp(self):
        self.gen = load('generate-core-bindings')
        self.contract = json.loads((ROOT / 'tools/bindings/contract.json').read_text())

    def test_committed_outputs_match_sources(self):
        for name, body in self.gen.outputs(self.contract).items():
            self.assertEqual((ROOT / name).read_text(), body, name)

    def test_rust_field_and_variant_changes_reach_both_languages(self):
        enum = self.gen.parse_model({'rust':'Phase','name':'Phase'}, 'pub enum Phase { Ready, Offline }')
        obj = self.gen.parse_model({'rust':'Snapshot','name':'Snapshot'}, 'pub struct Snapshot { pub phase: Phase, pub bytes: u64 }')
        kt = self.gen.kotlin(self.contract, [enum, obj]); swift = self.gen.swift(self.contract, [enum, obj])
        self.assertIn('OFFLINE', kt); self.assertIn('case offline', swift)
        self.assertIn('bytes:Long', kt); self.assertIn('bytes:UInt64', swift)

    def test_unsupported_wire_syntax_fails(self):
        for text in ('#[serde(rename_all = "camelCase")] pub enum X { Ready }', 'pub enum X { #[serde(skip)] Value }', 'pub enum X { Value(String) }', 'pub struct X { #[serde(flatten)] pub y: Y }'):
            with self.assertRaises(ValueError):
                self.gen.parse_model({'rust':'X','name':'X'}, text)
        with self.assertRaises(ValueError):
            self.gen.typename('Vec<String>', 'kotlin', [])

    def test_version_drift_fails(self):
        self.contract['version'] = 999
        with self.assertRaises(ValueError): self.gen.outputs(self.contract)

    def test_sdk_has_runtime_assets_without_ui_or_private_inputs(self):
        import subprocess
        sdk = load('package-core-sdk')
        tracked = set(subprocess.check_output(['git','ls-files','-z'], cwd=ROOT).decode().split('\0')) - {''}
        names = sdk.inputs(ROOT, tracked)
        self.assertIn('scripts/drive-key.py', names)
        self.assertIn('site/catalog/hosting-v1.json', names)
        self.assertIn('scripts/setup-file-services.py', names)
        self.assertFalse(any(n.startswith(('src-tauri/', 'src/', 'android/app/src/androidTest/')) or '.local.' in n for n in names))
        self.assertIn('android/native/src/lib.rs', names)
        self.assertIn('ios/native/src/lib.rs', names)
        self.assertTrue(set(names) <= tracked)

if __name__ == '__main__': unittest.main()
