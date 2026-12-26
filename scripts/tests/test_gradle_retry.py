import os
import pathlib
import subprocess
import tempfile
import unittest

ROOT=pathlib.Path(__file__).resolve().parents[2]

class Retry(unittest.TestCase):
    def test_only_maven_429_is_retried_and_failures_keep_status(self):
        with tempfile.TemporaryDirectory() as folder:
            p=pathlib.Path(folder)
            sleep=p/'sleep'
            sleep.write_text('#!/bin/sh\necho waited >> "$CHECK_DIR/waits"\n')
            sleep.chmod(0o700)
            env=dict(os.environ,PATH=folder+os.pathsep+os.environ['PATH'],CHECK_DIR=folder)
            script='echo tried >> "$CHECK_DIR/tries"; echo "Could not GET https://repo.maven.apache.org/maven2/example.pom. Received status code 429"; exit 3'
            r=subprocess.run(['bash',str(ROOT/'scripts/gradle-with-retry.sh'),'bash','-c',script],env=env,capture_output=True)
            self.assertEqual(r.returncode,3)
            self.assertEqual(len((p/'tries').read_text().splitlines()),3)
            self.assertEqual(len((p/'waits').read_text().splitlines()),2)
            r=subprocess.run(['bash',str(ROOT/'scripts/gradle-with-retry.sh'),'bash','-c','echo "test failure"; exit 7'],env=env,capture_output=True)
            self.assertEqual(r.returncode,7)
            self.assertEqual(len((p/'waits').read_text().splitlines()),2)
