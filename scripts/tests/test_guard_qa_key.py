"""Windows-native OpenSSH checks for the temporary, private QA key copy."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

HELPER=Path(__file__).resolve().parents[1]/'guard-qa-key-copy.ps1'


@unittest.skipUnless(os.name=='nt','Windows ACL and native OpenSSH required')
class PrivateKeyCopy(unittest.TestCase):
    def acl(self,path):
        environment=dict(os.environ,ST_QA_FIXTURE_KEY=str(path))
        return subprocess.run(['powershell.exe','-NoProfile','-Command','[IO.File]::GetAccessControl($env:ST_QA_FIXTURE_KEY).GetSecurityDescriptorSddlForm("All")'],env=environment,capture_output=True,text=True,check=True,timeout=10).stdout

    def run_ps(self,*args,ok=True):
        result=subprocess.run(['powershell.exe','-NoLogo','-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',str(HELPER),*map(str,args)],capture_output=True,text=True,encoding='utf-8',errors='replace',timeout=20)
        if ok:self.assertEqual(result.returncode,0,result.stderr)
        return result

    def test_native_openssh_accepts_copy_and_original_remains_unchanged(self):
        keygen=Path(os.environ['WINDIR'])/'System32/OpenSSH/ssh-keygen.exe'
        self.assertTrue(keygen.is_file(),'Native Windows OpenSSH is required')
        with tempfile.TemporaryDirectory(prefix='st-qa-key-fixture-') as name:
            source=Path(name)/'key with spaces'
            subprocess.run([str(keygen),'-q','-t','ed25519','-N','','-f',str(source)],check=True,capture_output=True,timeout=20)
            subprocess.run(['icacls.exe',str(source),'/grant','*S-1-1-0:(R)'],check=True,capture_output=True,timeout=10)
            original=source.read_bytes()
            before=self.acl(source)
            unsafe=subprocess.run([str(keygen),'-y','-f',str(source)],capture_output=True,text=True,timeout=10)
            self.assertNotEqual(unsafe.returncode,0,'Unsafe-key positive control was accepted by OpenSSH')
            info=json.loads(self.run_ps('-SourceKey',source).stdout)
            try:
                self.assertTrue(info['acl_verified'] and info['source_unchanged'])
                self.assertEqual(Path(info['copy_path']).read_bytes(),original)
                safe=subprocess.run([str(keygen),'-y','-f',info['copy_path']],capture_output=True,text=True,timeout=10)
                self.assertEqual(safe.returncode,0,safe.stderr)
                self.assertTrue(safe.stdout.startswith('ssh-ed25519 '))
                after=self.acl(source)
                self.assertEqual(before,after)
                self.assertEqual(source.read_bytes(),original)
            finally:self.run_ps('-RemoveCopy',info['cleanup_directory'])
            self.assertFalse(Path(info['cleanup_directory']).exists())
            self.assertEqual(source.read_bytes(),original)

    def test_cleanup_rejects_unrelated_directory(self):
        with tempfile.TemporaryDirectory(prefix='st-qa-key-unrelated-') as name:
            keep=Path(name)/'keep.txt';keep.write_text('keep')
            result=self.run_ps('-RemoveCopy',name,ok=False)
            self.assertNotEqual(result.returncode,0)
            self.assertEqual(keep.read_text(),'keep')

    def test_cleanup_refuses_unexpected_content_and_preserves_it(self):
        with tempfile.TemporaryDirectory(prefix='st-qa-key-source-') as name:
            source=Path(name)/'fixture';source.write_bytes(b'local disposable fixture bytes')
            info=json.loads(self.run_ps('-SourceKey',source).stdout)
            extra=Path(info['cleanup_directory'])/'keep.txt'
            try:
                extra.write_text('unexpected data')
                result=self.run_ps('-RemoveCopy',info['cleanup_directory'],ok=False)
                self.assertNotEqual(result.returncode,0)
                self.assertEqual(extra.read_text(),'unexpected data')
                self.assertTrue(Path(info['copy_path']).exists())
            finally:
                extra.unlink(missing_ok=True)
                self.run_ps('-RemoveCopy',info['cleanup_directory'])


if __name__=='__main__':unittest.main()
