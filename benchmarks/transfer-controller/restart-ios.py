#!/usr/bin/env python3
"""Restart a staged, isolated iOS Simulator app mid-SSH download.

Run testStageDownloadForRestart first and testVerifyDownloadRestart afterwards.
This does not imply iOS will relaunch a force-quit app without user interaction.
"""
import argparse
import json
from pathlib import Path
import subprocess
import time


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--device',required=True);p.add_argument('--bundle',required=True)
    p.add_argument('--output',type=Path,required=True);a=p.parse_args()
    if not any(prefix in a.bundle for prefix in ('.qacontroller.','.qatypeddrive.','.qacorefinal.')):raise ValueError('Only isolated QA bundle is allowed')
    def sim(*args):return subprocess.check_output(['xcrun','simctl',*args],text=True,stderr=subprocess.STDOUT)
    devices=json.loads(sim('list','devices','--json'))['devices']
    device=next((d for group in devices.values() for d in group if d['udid']==a.device),None)
    if device is None:raise ValueError('Requested QA simulator was not found')
    # Xcode may shut down a simulator it booted after test completion. Explicitly
    # boot the selected device before asking for its staged application container.
    if device['state']=='Shutdown':sim('boot',a.device)
    elif device['state'] not in ('Booted','Booting'):raise RuntimeError('QA simulator is busy: '+device['state'])
    sim('bootstatus',a.device,'-b')
    container=Path(sim('get_app_container',a.device,a.bundle,'data').strip())
    journal=next(container.rglob('queue-recovery.json'))
    root=journal.parent
    sim('launch',a.device,a.bundle)
    start=time.monotonic();partial=0
    while time.monotonic()-start<90:
        partial=max([p.stat().st_size for p in root.rglob('cipher.part') if p.exists()]+[0])
        if partial>65536:break
        time.sleep(.05)
    assert 65536<partial<12*1024*1024,partial
    sim('terminate',a.device,a.bundle)
    assert json.loads(journal.read_text())['enabled']
    resumed=time.monotonic();sim('launch',a.device,a.bundle)
    while journal.exists() and time.monotonic()-resumed<180:time.sleep(.2)
    assert not journal.exists(),'Recovery did not complete'
    result={'partial_cipher_bytes_at_kill':partial,'seconds_to_partial':resumed-start,'seconds_until_intent_removed':time.monotonic()-resumed,'pending_sha256_verification':True}
    a.output.write_text(json.dumps(result,indent=2)+'\n')
    sim('terminate',a.device,a.bundle)

if __name__=='__main__':main()
