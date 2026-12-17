#!/usr/bin/env python3
"""Restart an isolated debug Android app after actual partial SSH receive.

Requires the local Drive fixture already installed by the operator. Stores only
sizes, timings and test verdicts; no config or private keys in output.
"""
import argparse
import json
from pathlib import Path
import subprocess
import time


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--adb',required=True);p.add_argument('--output',type=Path,required=True)
    p.add_argument('--package',default='dev.secrettunnel.android.testbuild')
    a=p.parse_args();pkg=a.package
    if not pkg.endswith('.testbuild'):raise ValueError('Only isolated test app is allowed')
    def adb(*args):return subprocess.check_output([a.adb,*args],text=True,stderr=subprocess.STDOUT)
    # A fresh isolated install asks for notifications when MainActivity resumes.
    # That modal pauses lifecycle recovery, so grant only the QA app's declared
    # permission before timing restart (never alter the production application).
    if int(adb('shell','getprop','ro.build.version.sdk').strip()) >= 33:
        adb('shell','pm','grant',pkg,'android.permission.POST_NOTIFICATIONS')
    def test(method,phase):
        output=adb('shell','am','instrument','-w','-e','class','dev.secrettunnel.android.DriveDownloadRecoveryTest#'+method,'-e','download-restart-phase',phase,pkg+'.test/androidx.test.runner.AndroidJUnitRunner')
        if 'OK (1 test)' not in output:raise AssertionError(output)
    test('stagePersistentDownload','stage')
    adb('shell','am','start','-n',pkg+'/dev.secrettunnel.android.MainActivity')
    start=time.monotonic();partial=0
    while time.monotonic()-start<90:
        files=adb('shell','run-as',pkg,'find','no_backup/drive-v1','-name','cipher.part').splitlines()
        for file in files:
            partial=int(adb('shell','run-as',pkg,'stat','-c','%s',file).strip())
            if partial>65536:break
        if partial>65536:break
        time.sleep(.1)
    assert 65536<partial<12*1024*1024,partial
    adb('shell','am','force-stop',pkg)
    intent=json.loads(adb('shell','run-as',pkg,'cat','no_backup/drive-v1/queue-recovery.json'))
    assert intent['enabled']
    adb('shell','am','start','-n',pkg+'/dev.secrettunnel.android.MainActivity')
    resumed=time.monotonic()
    while time.monotonic()-resumed<180:
        exists=adb('shell',f"run-as {pkg} sh -c 'test -f no_backup/drive-v1/queue-recovery.json && echo pending || echo done'")
        if 'done' in exists:break
        time.sleep(.25)
    else:raise TimeoutError('Recovery did not complete')
    adb('shell','am','force-stop',pkg)
    test('verifyPersistentDownload','verify')
    a.output.write_text(json.dumps({'partial_cipher_bytes_at_kill':partial,'seconds_to_relaunch':resumed-start,'seconds_until_restored_and_verified':time.monotonic()-resumed,'sha256_and_both_files_verified':True},indent=2)+'\n')

if __name__=='__main__':main()
