#!/usr/bin/env python3
"""Interleaved native SSH A/B against a disposable, pinned Ubuntu SSH host.

Uses the same agent and server endpoints for both executables. No public downloads,
secrets or addresses are included in output. The fixture file stays private.
"""
import argparse
import concurrent.futures
import hashlib
import json
from pathlib import Path
import socket
import statistics
import subprocess
import sys
import time

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'ssh-transport'))
from matrix import tcp_load, voice


def one(binary, config, endpoints, trace):
    start=time.monotonic()
    with trace.open('w') as log:
        proc=subprocess.Popen([binary,config['host'],str(config['port']),config['user'],config['key_path'],config['host_key_sha256']],stdout=log,stderr=subprocess.STDOUT)
        try:
            while time.monotonic()-start<30:
                if 'READY:' in trace.read_text():break
                if proc.poll() is not None:raise RuntimeError('SSH startup failed; inspect private trace')
                time.sleep(.025)
            else:raise TimeoutError('SSH startup')
            startup=1000*(time.monotonic()-start)
            total_start=time.monotonic()
            with concurrent.futures.ThreadPoolExecutor(max_workers=9) as pool:
                audio=pool.submit(voice,1082,'127.0.0.1',endpoints['udp_port'],5,total_start)
                bulk=[pool.submit(tcp_load,1082,'127.0.0.1',endpoints['tcp_port'],2*1024*1024) for _ in range(8)]
                transfers=[p.result() for p in bulk]
                seconds=max(p['finished_monotonic'] for p in transfers)-total_start
                udp=audio.result()
            return {'startup_ms':startup,'tcp_bytes':sum(p['bytes'] for p in transfers),'tcp_seconds':seconds,
                    'tcp_mbps':8*sum(p['bytes'] for p in transfers)/seconds/1e6,
                    'udp_sent':udp['sent'],'udp_received':udp['received'],'udp_p95_ms':udp['p95_all_received_ms']}
        finally:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--baseline',required=True);p.add_argument('--candidate',required=True)
    p.add_argument('--fixture',type=Path,required=True);p.add_argument('--endpoints',type=Path,required=True)
    p.add_argument('--output',type=Path,required=True);p.add_argument('--pairs',type=int,default=5)
    a=p.parse_args();cfg=json.loads(a.fixture.read_text());ends=json.loads(a.endpoints.read_text())
    rows=[]
    for index in range(a.pairs):
        for name in (['baseline','candidate'] if index%2==0 else ['candidate','baseline']):
            result=one(getattr(a,name),cfg,ends,a.fixture.parent/f'{name}-{index}.trace')
            rows.append({'pair':index,'variant':name,**result});print(name,index,round(result['tcp_mbps'],2),flush=True)
    summary={name:{key:statistics.median(r[key] for r in rows if r['variant']==name) for key in ['startup_ms','tcp_mbps','udp_p95_ms']} for name in ['baseline','candidate']}
    result={'scenario':'8 concurrent 2 MiB TCP downloads + 250x160 byte UDP echo, local Ubuntu VM, debug ring builds, paced loopback endpoints',
            'baseline_sha256':hashlib.sha256(Path(a.baseline).read_bytes()).hexdigest(),'candidate_sha256':hashlib.sha256(Path(a.candidate).read_bytes()).hexdigest(),
            'summary':summary,'runs':rows,'limits':'QEMU and synthetic byte relay; not a WAN or physical-device performance claim. Endpoints pace each TCP stream at ~3 MiB/s.'}
    a.output.parent.mkdir(parents=True,exist_ok=True);a.output.write_text(json.dumps(result,indent=2)+'\n')

if __name__=='__main__':main()
