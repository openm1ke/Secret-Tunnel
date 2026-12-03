#!/usr/bin/env python3
"""Research only: keep one kernel capture handle across worker crashes.

Captures only synthetic UDP probes to a documentation IP and a dedicated port.
Does not install a service, change adapters/firewall, or implement per-app routing.
"""
import argparse
import ctypes
from ctypes import wintypes as wt
import importlib.util
import json
import os
from pathlib import Path
import secrets
import socket
import struct
import subprocess
import sys
import threading
import time

spec=importlib.util.spec_from_file_location('dns_proof',Path(__file__).with_name('check-windows-system-dns.py'))
proof=importlib.util.module_from_spec(spec)
spec.loader.exec_module(proof)
FILTER='outbound and not loopback and ip.DstAddr == 203.0.113.53 and udp.DstPort == 53453'

def kernel():
    api=ctypes.WinDLL('kernel32',use_last_error=True)
    api.GetCurrentProcess.restype=wt.HANDLE
    api.OpenProcess.argtypes=[wt.DWORD,wt.BOOL,wt.DWORD]
    api.OpenProcess.restype=wt.HANDLE
    api.DuplicateHandle.argtypes=[wt.HANDLE,wt.HANDLE,wt.HANDLE,ctypes.POINTER(wt.HANDLE),wt.DWORD,wt.BOOL,wt.DWORD]
    api.DuplicateHandle.restype=wt.BOOL
    api.CloseHandle.argtypes=[wt.HANDLE]
    api.CloseHandle.restype=wt.BOOL
    return api

def worker(component):
    api=proof.WinDivert(component)
    api.dll.WinDivertSend.argtypes=[wt.HANDLE,ctypes.c_void_p,ctypes.c_uint,ctypes.POINTER(ctypes.c_uint),ctypes.c_void_p]
    api.dll.WinDivertSend.restype=wt.BOOL
    handle=int(sys.stdin.readline().strip())
    packet=ctypes.create_string_buffer(65575)
    address=ctypes.create_string_buffer(128)
    length=ctypes.c_uint()
    print('WORKER_READY',flush=True)
    while True:
        if not api.dll.WinDivertRecv(handle,packet,len(packet),ctypes.byref(length),address):
            raise ctypes.WinError(ctypes.get_last_error())
        if not api.dll.WinDivertSend(handle,packet,length.value,None,address):
            raise ctypes.WinError(ctypes.get_last_error())

def start_worker(component,handle):
    child=subprocess.Popen([sys.executable,str(Path(__file__).resolve()),'--worker','--component',str(component)],
                           stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
    ready=threading.Event()
    diagnostics=[]
    def read():
        for line in child.stdout:
            if line.strip()==b'WORKER_READY': ready.set()
            elif len(diagnostics)<8: diagnostics.append(line.decode(errors='replace').strip())
    threading.Thread(target=read,daemon=True).start()
    api=kernel()
    process=api.OpenProcess(0x40,False,child.pid)  # Only duplicate a handle into our own child.
    remote=wt.HANDLE()
    try:
        if not process or not api.DuplicateHandle(api.GetCurrentProcess(),handle,process,ctypes.byref(remote),0,False,2):
            raise ctypes.WinError(ctypes.get_last_error())
        child.stdin.write((str(remote.value)+'\n').encode());child.stdin.flush()
        if not ready.wait(8): raise RuntimeError('Worker startup failed: '+' | '.join(diagnostics))
        return child
    except BaseException:
        child.kill();child.wait(5)
        child.stdin.close();child.stdout.close()
        raise
    finally:
        if process: api.CloseHandle(process)

def stop_worker(child):
    if child:
        if child.poll() is None: child.kill()
        child.wait(5)
        child.stdin.close();child.stdout.close()

def probe(observer,prefix,label):
    name=prefix+'-'+label+'.test.'
    observer.watch(label,name)
    payload=struct.pack('!6H',9,0x100,1,0,0,0)
    payload+=b''.join(bytes([len(p)])+p.encode() for p in name.rstrip('.').split('.'))+b'\0\0\1\0\1'
    with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as client: client.sendto(payload,('203.0.113.53',53453))

def wait_forwarded(observer,label):
    deadline=time.monotonic()+3
    while not observer.counts[label] and time.monotonic()<deadline: time.sleep(.02)
    assert observer.counts[label]>0 and not observer.error,label+': capture path did not forward'

def run(component):
    api=proof.WinDivert(component)
    api.dll.WinDivertGetParam.argtypes=[wt.HANDLE,ctypes.c_int,ctypes.POINTER(ctypes.c_uint64)]
    api.dll.WinDivertGetParam.restype=wt.BOOL
    observer=proof.Observer(api,-2000,FILTER)
    handle=child=None
    prefix='st-handoff-'+secrets.token_hex(4)
    checks=[]
    try:
        probe(observer,prefix,'baseline');wait_forwarded(observer,'baseline')
        handle=api.open(FILTER,123,0)
        queue_ms=ctypes.c_uint64()
        assert api.dll.WinDivertGetParam(handle,1,ctypes.byref(queue_ms)),'Queue time unavailable'
        assert 1<=queue_ms.value<=16000,'Unexpected queue lifetime'
        for cycle in range(3):
            child=start_worker(component,handle)
            label=f'live-{cycle}'
            probe(observer,prefix,label);wait_forwarded(observer,label)
            stop_worker(child);child=None
            label=f'crashed-{cycle}'
            probe(observer,prefix,label)
            deadline=time.monotonic()+queue_ms.value/1000+.3
            while time.monotonic()<deadline:
                assert observer.counts[label]==0 and not observer.error,'Capture was released when a worker died'
                time.sleep(.02)
            checks.append(f'worker-crash-{cycle+1}')
        child=start_worker(component,handle)
        probe(observer,prefix,'resumed');wait_forwarded(observer,'resumed')
        stop_worker(child);child=None
        assert api.dll.WinDivertClose(handle),'Cannot release the keeper handle'
        handle=None
        probe(observer,prefix,'released');wait_forwarded(observer,'released')
        return {'status':'PASS','scenarios':checks+['same-handle-resume','explicit-release'],
                'queue_time_ms':queue_ms.value,'direct_probes_while_worker_dead':0,
                'scope':'shared kernel capture handle for one synthetic UDP tuple; no SSH, per-app policy, service or keeper-crash guarantee'}
    finally:
        stop_worker(child)
        if handle: api.dll.WinDivertClose(handle)
        observer.stop()

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--component',type=Path,required=True)
    parser.add_argument('--output',type=Path)
    parser.add_argument('--worker',action='store_true')
    args=parser.parse_args()
    if os.name!='nt': raise SystemExit('Windows required')
    if args.worker: worker(args.component.resolve())
    else:
        result={'status':'FAIL'}
        try: result=run(args.component.resolve())
        except BaseException as error:
            result['reason']=str(error)
            raise
        finally:
            if args.output:
                args.output.parent.mkdir(parents=True,exist_ok=True)
                args.output.write_text(json.dumps(result,indent=2)+'\n')
        print(json.dumps(result))
