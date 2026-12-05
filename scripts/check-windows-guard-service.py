#!/usr/bin/env python3
"""Real SCM proof: selected/helper TCP+UDP, controller/worker/service failures.

Installs only the QA service on an isolated administrator Windows runner. The
service owns a full capture while active. All profiles/payloads are synthetic.
"""
import argparse
import ctypes
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from ctypes import wintypes
import importlib.util
import json
import os
import queue
from pathlib import Path
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

spec=importlib.util.spec_from_file_location('dns_proof',Path(__file__).with_name('check-windows-system-dns.py'))
proof=importlib.util.module_from_spec(spec);spec.loader.exec_module(proof)


class EchoSocks(proof.Socks):
    def __init__(self,*args,**kwargs):
        self.echo_udp=0
        super().__init__(*args,**kwargs)
        self.workers=threading.BoundedSemaphore(256)
    def answer(self,body,protocol):
        if len(body)>=17 and body[4:6]==b'\0\1':return super().answer(body,protocol)
        if protocol=='udp':
            with self.lock:self.echo_udp+=1
        return body

    def connection(self,client):
        try:
            client.settimeout(4)
            version,methods=proof.read_exact(client,2);assert version==5
            proof.read_exact(client,methods);client.sendall(b'\x05\0')
            _,command,_,atyp=proof.read_exact(client,4)
            proof.socks_address(client,atyp);port=struct.unpack('!H',proof.read_exact(client,2))[0]
            if command==3:
                client.sendall(b'\x05\0\0\x01\x7f\0\0\x01'+struct.pack('!H',self.udp_port))
                client.settimeout(.2)
                while not self.closed.is_set():
                    try:
                        if not client.recv(1):break
                    except socket.timeout:continue
            elif command==1 and port in (53,53454):
                client.sendall(b'\x05\0\0\x01\x7f\0\0\x01\0\0')
                while not self.closed.is_set():
                    if port==53:
                        size=struct.unpack('!H',proof.read_exact(client,2))[0]
                        answer=super().answer(proof.read_exact(client,size),'tcp')
                        client.sendall(struct.pack('!H',len(answer))+answer)
                    else:
                        body=client.recv(65535)
                        if not body:break
                        client.sendall(body)
        except (OSError,ValueError,AssertionError,struct.error):pass
        finally:
            with self.lock:self.clients.discard(client)
            client.close();self.workers.release()


class SocksProcess:
    """Change the listener's owner PID, not just its sockets in one Python PID."""
    def __init__(self,port=0):
        self.process=subprocess.Popen([sys.executable,str(Path(__file__).resolve()),'--socks-child',str(port)],
            stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,encoding='utf-8',errors='replace')
        output=queue.Queue(maxsize=1)
        threading.Thread(target=lambda:output.put(self.process.stdout.readline()),daemon=True).start()
        try:
            self.info=json.loads(output.get(timeout=5))
            assert self.info['pid']==self.process.pid and self.info['status']=='READY'
        except BaseException:
            self.stop(True);raise

    def stop(self,force=False):
        process,self.process=self.process,None
        if process is None:return
        try:
            if process.poll() is None:
                if force:process.kill()
                else:process.stdin.write('stop\n');process.stdin.flush()
            process.communicate(timeout=6)
        finally:
            if process.poll() is None:process.kill();process.wait(5)
            for stream in (process.stdin,process.stdout,process.stderr):stream.close()
            # Do not keep a terminated Windows process object queryable through
            # this parent's open handle: real GUI relaunch need not retain one.
            if os.name=='nt':process._handle.Close()


def command(executable,*args,ok=True,timeout=25):
    result=subprocess.run([str(executable),*map(str,args)],capture_output=True,text=True,encoding='utf-8',errors='replace',timeout=timeout)
    if ok and result.returncode:raise AssertionError('Guard fixture failed: '+result.stdout[-1000:]+result.stderr[-1800:])
    return result


def status(executable):
    result=command(executable,'--status',ok=False)
    return None if result.returncode else json.loads(result.stdout)


def ready(executable,old_pid=None,trace=None):
    deadline=time.monotonic()+25;last=None
    while time.monotonic()<deadline:
        last=status(executable)
        if trace is not None:
            trace.append({'at_ms':time.time_ns()//1_000_000,'monotonic_ms':round(time.monotonic()*1000,3),'status':last})
        if last and last['active'] and last['ready'] and (old_pid is None or last['pid']!=old_pid):return last
        time.sleep(.15)
    raise AssertionError('Service did not recover: '+str(last))


def inactive(executable):
    deadline=time.monotonic()+25
    while time.monotonic()<deadline:
        last=status(executable)
        if last and not last['active'] and not last['ready']:return last
        time.sleep(.15)
    raise AssertionError('Service did not become inactive')


def first_dns_after_restart(cycle,tcp,direct_socks=None):
    # Fresh names/IDs avoid a cached answer hiding the first UDP association.
    # A separate synthetic address excludes late TCP teardown from the DNS
    # proofs run earlier on this same runner, before this policy was installed.
    destination=('203.0.113.54',53)
    name=f'st-service-restart-{cycle}-{int(tcp)}-{int(direct_socks is not None)}.test'
    body=struct.pack('!6H',0x5a00+cycle,0x100,1,0,0,0)+b''.join(bytes([len(label)])+label.encode() for label in name.split('.'))+b'\0\0\x01\0\x01'
    if direct_socks is not None:
        assert not tcp
        with socket.create_connection(('127.0.0.1',direct_socks),timeout=4) as control, socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as client:
            control.sendall(b'\x05\x01\0');assert proof.read_exact(control,2)==b'\x05\0'
            control.sendall(b'\x05\x03\0\x01'+b'\0'*6);reply=proof.read_exact(control,10)
            assert reply[:4]==b'\x05\0\0\x01'
            relay=(socket.inet_ntoa(reply[4:8]),struct.unpack('!H',reply[8:])[0])
            header=b'\0\0\0\x01'+socket.inet_aton(destination[0])+struct.pack('!H',destination[1])
            client.settimeout(4);client.sendto(header+body,relay);answer,peer=client.recvfrom(1024)
            assert peer==relay and answer[:10]==header and answer[10:12]==body[:2]
            assert socket.inet_aton(proof.ANSWER) in answer[10:]
        return
    with socket.socket(socket.AF_INET,socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as client:
        client.settimeout(4)
        if tcp:
            client.connect(destination);client.sendall(struct.pack('!H',len(body))+body)
            answer=proof.read_exact(client,struct.unpack('!H',proof.read_exact(client,2))[0])
        else:
            client.sendto(body,destination);answer,peer=client.recvfrom(1024)
            assert peer==destination,'Unexpected DNS source'
        assert answer[:2]==body[:2] and socket.inet_aton(proof.ANSWER) in answer,'First DNS answer after restart was missing'


def compare_first_dns(cycle,port,selected=None):
    paths=['direct_socks_udp','native_dns_udp']+(['selected_udp'] if selected else [])
    barrier=threading.Barrier(len(paths))
    def run(path):
        barrier.wait(timeout=5);began=time.perf_counter();started_at_ms=time.time_ns()//1_000_000
        details={}
        try:
            if path=='selected_udp':
                probe=command(selected,'--probe','udp',53454,f'st-worker-first-{cycle}',ok=False)
                details={'exit_code':probe.returncode,'stdout':probe.stdout,'stderr':probe.stderr}
                if probe.returncode:raise AssertionError('Selected first UDP probe failed')
            else:
                first_dns_after_restart(cycle,False,port if path=='direct_socks_udp' else None)
            return {'ok':True,'started_at_ms':started_at_ms,'elapsed_ms':round((time.perf_counter()-began)*1000,3),**details}
        except Exception as error:
            return {'ok':False,'started_at_ms':started_at_ms,'elapsed_ms':round((time.perf_counter()-began)*1000,3),
                    'error':str(error),'kind':type(error).__name__,'errno':getattr(error,'errno',None),'winerror':getattr(error,'winerror',None),**details}
    with ThreadPoolExecutor(max_workers=len(paths)) as pool:
        futures={path:pool.submit(run,path) for path in paths}
        return {path:future.result() for path,future in futures.items()}


@contextmanager
def ongoing_traffic(executable,measurements,label):
    process=subprocess.Popen([str(executable),'--traffic-probe'],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,encoding='utf-8',errors='replace')
    started=queue.Queue(maxsize=1)
    threading.Thread(target=lambda:started.put(process.stdout.readline()),daemon=True).start()
    try:
        assert started.get(timeout=5).strip()=='TRAFFIC_STARTED','Continuous traffic did not start'
        yield time.monotonic()
        output,error=process.communicate(timeout=20)
        assert process.returncode==0,'Continuous traffic failed: '+output+error
        result=json.loads(output);assert result['received']>0 and result['wrong_receiver']==0
        measurements[label]=result
    finally:
        if process.poll() is None:process.kill();process.wait(5)
        process.stdout.close();process.stderr.close()


def suspend_guard_process(pid,image):
    """Suspend only threads belonging to an identified QA process; retain handles."""
    kernel=ctypes.WinDLL('kernel32',use_last_error=True)
    class ThreadEntry(ctypes.Structure):
        _fields_=[('size',wintypes.DWORD),('usage',wintypes.DWORD),('tid',wintypes.DWORD),('pid',wintypes.DWORD),('base',wintypes.LONG),('delta',wintypes.LONG),('flags',wintypes.DWORD)]
    for name in ['OpenProcess','OpenThread','CreateToolhelp32Snapshot']:
        getattr(kernel,name).restype=wintypes.HANDLE
    kernel.OpenProcess.argtypes=[wintypes.DWORD,wintypes.BOOL,wintypes.DWORD]
    kernel.OpenThread.argtypes=[wintypes.DWORD,wintypes.BOOL,wintypes.DWORD]
    kernel.CreateToolhelp32Snapshot.argtypes=[wintypes.DWORD,wintypes.DWORD]
    kernel.CloseHandle.argtypes=[wintypes.HANDLE]
    kernel.QueryFullProcessImageNameW.argtypes=[wintypes.HANDLE,wintypes.DWORD,wintypes.LPWSTR,ctypes.POINTER(wintypes.DWORD)]
    kernel.Thread32First.argtypes=kernel.Thread32Next.argtypes=[wintypes.HANDLE,ctypes.POINTER(ThreadEntry)]
    kernel.GetProcessIdOfThread.argtypes=[wintypes.HANDLE]
    kernel.SuspendThread.argtypes=kernel.ResumeThread.argtypes=[wintypes.HANDLE]
    kernel.SuspendThread.restype=kernel.ResumeThread.restype=wintypes.DWORD
    process=kernel.OpenProcess(0x1000,False,pid);assert process,'Cannot identify QA process'
    snapshot=None;threads=[]
    try:
        path=ctypes.create_unicode_buffer(32768);length=wintypes.DWORD(32768)
        assert kernel.QueryFullProcessImageNameW(process,0,path,ctypes.byref(length))
        expected=Path(os.environ['ProgramFiles'])/'Secret Tunnel Guard QA'/image
        assert os.path.normcase(path.value)==os.path.normcase(str(expected)),'Unexpected process image'
        snapshot=kernel.CreateToolhelp32Snapshot(4,0);assert snapshot!=ctypes.c_void_p(-1).value
        entry=ThreadEntry();entry.size=ctypes.sizeof(entry)
        found=kernel.Thread32First(snapshot,ctypes.byref(entry))
        while found:
            if entry.pid==pid:
                handle=kernel.OpenThread(2|0x0800,False,entry.tid)
                if handle:
                    if kernel.GetProcessIdOfThread(handle)==pid and kernel.SuspendThread(handle)!=0xffffffff:threads.append(handle)
                    else:kernel.CloseHandle(handle)
            found=kernel.Thread32Next(snapshot,ctypes.byref(entry))
        assert threads,'No QA threads were suspended'
        def resume():
            for handle in threads:kernel.ResumeThread(handle);kernel.CloseHandle(handle)
            threads.clear()
        return resume
    except BaseException:
        for handle in threads:kernel.ResumeThread(handle);kernel.CloseHandle(handle)
        raise
    finally:
        if snapshot:kernel.CloseHandle(snapshot)
        kernel.CloseHandle(process)


def unprivileged_access_denied():
    # A deny-only Administrators SID models an ordinary local caller without
    # creating an account or exposing credentials on the test runner.
    kernel=ctypes.WinDLL('kernel32',use_last_error=True)
    security=ctypes.WinDLL('advapi32',use_last_error=True)
    class SidAttributes(ctypes.Structure):
        _fields_=[('sid',ctypes.c_void_p),('attributes',wintypes.DWORD)]
    kernel.GetCurrentProcess.restype=wintypes.HANDLE
    kernel.CloseHandle.argtypes=[wintypes.HANDLE]
    kernel.LocalFree.argtypes=[ctypes.c_void_p]
    kernel.CreateFileW.argtypes=[wintypes.LPCWSTR,wintypes.DWORD,wintypes.DWORD,ctypes.c_void_p,wintypes.DWORD,wintypes.DWORD,wintypes.HANDLE]
    kernel.CreateFileW.restype=wintypes.HANDLE
    security.OpenProcessToken.argtypes=[wintypes.HANDLE,wintypes.DWORD,ctypes.POINTER(wintypes.HANDLE)]
    security.ConvertStringSidToSidW.argtypes=[wintypes.LPCWSTR,ctypes.POINTER(ctypes.c_void_p)]
    security.CreateRestrictedToken.argtypes=[wintypes.HANDLE,wintypes.DWORD,wintypes.DWORD,ctypes.POINTER(SidAttributes),wintypes.DWORD,ctypes.c_void_p,wintypes.DWORD,ctypes.c_void_p,ctypes.POINTER(wintypes.HANDLE)]
    security.ImpersonateLoggedOnUser.argtypes=[wintypes.HANDLE]
    token=wintypes.HANDLE();restricted=wintypes.HANDLE();admin=ctypes.c_void_p()
    root=Path(os.environ['ProgramFiles'])/'Secret Tunnel Guard QA'
    invalid=ctypes.c_void_p(-1).value
    try:
        assert security.OpenProcessToken(kernel.GetCurrentProcess(),0x000e,ctypes.byref(token)),ctypes.get_last_error()
        assert security.ConvertStringSidToSidW('S-1-5-32-544',ctypes.byref(admin)),ctypes.get_last_error()
        disabled=SidAttributes(admin,0)
        assert security.CreateRestrictedToken(token,1,1,ctypes.byref(disabled),0,None,0,None,ctypes.byref(restricted)),ctypes.get_last_error()
        assert security.ImpersonateLoggedOnUser(restricted),ctypes.get_last_error()
        try:
            # First ensure the restricted token still has ordinary user access.
            handle=kernel.CreateFileW(str(Path(os.environ['WINDIR'])/'win.ini'),0x80000000,7,None,3,0,None)
            assert handle!=invalid,'Restricted-token positive control failed'
            kernel.CloseHandle(handle)
            targets=[(r'\\.\pipe\SecretTunnelGuardQa.v1',0xc0000000,3),
                     (str(root/'policy.json'),0x80000000,3),
                     (str(root/'ProxyBridge_CLI.exe'),0x40000000,3),
                     (str(root/'unauthorized-write.tmp'),0x40000000,1)]
            for path,access,creation in targets:
                handle=kernel.CreateFileW(path,access,0 if path.startswith('\\\\.\\pipe\\') else 7,None,creation,0,None)
                error=ctypes.get_last_error()
                if handle!=invalid:kernel.CloseHandle(handle)
                assert handle==invalid and error==5,'Unprivileged access was not denied: '+path+' error='+str(error)
        finally:
            assert security.RevertToSelf(),ctypes.get_last_error()
    finally:
        if restricted:kernel.CloseHandle(restricted)
        if token:kernel.CloseHandle(token)
        if admin:kernel.LocalFree(admin)


def run(component,fixture,installer_control=None):
    if installer_control:
        command(installer_control,'check-qa-scope')
    api=proof.WinDivert(component)
    protected=proof.Observer(api,-2000,'outbound and not loopback and ((ip.DstAddr == 203.0.113.53 and (udp.DstPort == 53454 or tcp.DstPort == 53454 or udp.DstPort == 67 or udp.DstPort == 546)) or (ip.DstAddr == 203.0.113.54 and (udp.DstPort == 53 or tcp.DstPort == 53)))',sample_headers=True)
    direct=proof.Observer(api,-2000,'outbound and not loopback and ip.DstAddr == 203.0.113.53 and udp.DstPort == 53455')
    socks=EchoSocks('st-service');checks=[];measurements={}
    try:
        with tempfile.TemporaryDirectory(prefix='st-guard-scm-') as name:
            root=Path(name)
            selected=root/'GuardProtectedProbe.exe';helper=root/'GuardHelperProbe.exe';other=root/'GuardDirectProbe.exe'
            for path in (selected,helper,other):shutil.copyfile(fixture,path)
            command(other,'--probe','udp',53455,'baseline','send')
            deadline=time.monotonic()+3
            while not direct.count and time.monotonic()<deadline:time.sleep(.02)
            assert direct.count>0 and not direct.error,'Physical positive control is unavailable'
            if installer_control:
                command(installer_control,'check-update')
                command(installer_control,'uninstall')
            command(fixture,'--install',component)
            profile={'Version':'1.0','SecretTunnelSystemDns':True,'LocalhostViaProxy':False,'IsTrafficLoggingEnabled':False,
                'ProxyConfigs':[{'Id':1,'Name':'Test','Type':'SOCKS5','Host':'127.0.0.1','Port':str(socks.port),'Username':'','Password':'','SendDomainToProxy':False}],
                'ProxyRules':[{'Name':'Protected applications','ProcessName':selected.name+';'+helper.name,'TargetHosts':'*','TargetPorts':'*','TargetDomains':'*','Protocol':'BOTH','Action':'PROXY','ProxyConfigId':1,'IsEnabled':True,'LocalhostViaProxy':False},
                              {'Name':'Others direct','ProcessName':'*','TargetHosts':'*','TargetPorts':'*','TargetDomains':'*','Protocol':'BOTH','Action':'DIRECT','ProxyConfigId':1,'IsEnabled':True,'LocalhostViaProxy':False}]}
            path=root/'profile.json';path.write_text(json.dumps(profile))
            command(fixture,'--request',path);live=ready(fixture)
            checks.append('controller-exit-keeps-policy')
            unprivileged_access_denied();checks.append('unprivileged-pipe-policy-and-binary-access-denied')
            altered=root/'altered-component';shutil.copytree(component,altered)
            with (altered/'ProxyBridgeCore.dll').open('ab') as out:out.write(b'invalid-payload')
            assert command(fixture,'--install',altered,ok=False).returncode!=0,'Modified payload was accepted'
            assert ready(fixture)['pid']==live['pid'],'Rejected payload disrupted active protection'
            checks.append('modified-payload-rejected-without-dropping-protection')

            def traffic(label):
                for exe in (selected,helper):
                    for protocol in ('tcp','udp'):command(exe,'--probe',protocol,53454,'st-'+label+'-'+protocol)
                before=direct.count;command(other,'--probe','udp',53455,'direct-'+label,'send')
                deadline=time.monotonic()+3
                while direct.count==before and time.monotonic()<deadline:time.sleep(.02)
                assert direct.count>before and not direct.error,'Unselected UDP was blocked'
                assert protected.count==0 and not protected.error,'Protected traffic went direct: '+str(protected.samples)

            traffic('healthy');checks.append('selected-helper-tcp-udp-unselected-direct')
            concurrent=json.loads(command(selected,'--multi-probe').stdout)
            measurements['udp_concurrency']=concurrent
            assert concurrent['received']==64 and concurrent['wrong_receiver']==0
            checks.append('concurrent-udp-preserves-16-client-identities')
            for batch in range(3):
                for cycle in range(8):
                    result=json.loads(command(selected,'--multi-probe').stdout)
                    assert result['received']==64 and result['wrong_receiver']==0
                time.sleep(1.2)
            measurements['udp_churn']={'clients':384,'replies':1536,'wrong_receiver':0}
            checks.append('closed-udp-sockets-reclaim-associations')

            secondary=EchoSocks('st-secondary')
            try:
                voice=json.loads(json.dumps(profile))
                extra=dict(voice['ProxyConfigs'][0]);extra.update(Id=2,Port=str(secondary.port));voice['ProxyConfigs'].append(extra)
                rule=dict(voice['ProxyRules'][0]);rule.update(ProcessName=helper.name,Protocol='UDP',ProxyConfigId=2)
                voice['ProxyRules'].insert(0,rule)
                voice_path=root/'voice.json';voice_path.write_text(json.dumps(voice))
                command(fixture,'--request',voice_path);live=ready(fixture)
                main_before=socks.echo_udp;second_before=secondary.echo_udp
                command(helper,'--multi-probe')
                assert secondary.echo_udp-second_before==64 and socks.echo_udp==main_before,'Marked UDP used the wrong channel'
                command(selected,'--multi-probe');assert socks.echo_udp-main_before==64
                secondary.stop()
                with ongoing_traffic(selected,measurements,'primary_while_secondary_down'):
                    assert command(helper,'--multi-probe',ok=False).returncode!=0
                assert protected.count==0,'Secondary failure caused direct fallback'
            finally:secondary.stop()
            command(fixture,'--request',path);live=ready(fixture)
            checks.append('secondary-udp-route-and-failure-isolation')

            # Model GUI/SSH returning on the same TCP port with a new UDP relay,
            # without replacing the still healthy native worker or its leases.
            for cycle in range(3):
                pid=live['pid'];port=socks.port;old_udp=socks.udp_port
                with ongoing_traffic(selected,measurements,f'socks_restart_{cycle+1}') as stream_began:
                    socks.stop()
                    with socket.socket() as reservation, socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as old_relay:
                        reservation.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
                        reservation.bind(('127.0.0.1',port))
                        old_relay.bind(('127.0.0.1',old_udp))
                        observed=command(other,'--watch-socks',f'127.0.0.1:{port}',1,ok=False)
                        samples=[json.loads(line) for line in observed.stdout.splitlines()]
                        assert observed.returncode!=0 and samples[-1]['ready'] is False
                        assert any(row.get('sample',{}).get('stage')=='connect' for row in samples)
                        time.sleep(1)
                        reservation.close()
                        socks=EchoSocks('st-service',port=port)
                        assert socks.udp_port!=old_udp,'Restart did not exercise a new UDP relay'
                    handshake=command(other,'--watch-socks',f'127.0.0.1:{port}',3)
                    assert json.loads(handshake.stdout.splitlines()[-1])['ready']
                    recovered_after_ms=round((time.monotonic()-stream_began)*1000)
                    began=time.monotonic()
                    first_dns_after_restart(cycle,False);first_dns_after_restart(cycle,True)
                    measurements[f'socks_restart_first_dns_{cycle+1}_ms']=round((time.monotonic()-began)*1000)
                    traffic('socks-restarted-'+str(cycle))
                    assert ready(fixture)['pid']==pid,'SOCKS recovery unexpectedly replaced the native worker'
                assert measurements[f'socks_restart_{cycle+1}']['last_reply_ms']>recovered_after_ms+100,'The surviving UDP stream did not recover after the restart'
            checks.append('three-socks-restarts-first-dns-and-udp-recover-with-same-worker')

            child=SocksProcess()
            try:
                owner_profile=json.loads(json.dumps(profile))
                owner_profile['ProxyConfigs'][0]['Port']=str(child.info['port'])
                owner_path=root/'owner-restart.json';owner_path.write_text(json.dumps(owner_profile))
                command(fixture,'--request',owner_path);live=ready(fixture)
                for cycle,force in enumerate((True,True,True,False)):
                    port=child.info['port'];old_pid=child.info['pid'];worker=live['pid']
                    command(other,'--watch-socks',f'127.0.0.1:{port}',3)
                    child.stop(force)
                    child=SocksProcess(port)
                    assert child.info['pid']!=old_pid,'Listener owner did not change'
                    began=time.perf_counter()
                    handshake=command(other,'--watch-socks',f'127.0.0.1:{port}',16,ok=False,timeout=20)
                    elapsed=time.perf_counter()-began
                    measurements[f'socks_owner_restart_{cycle+1}']={'forced':force,'old_pid':old_pid,'new_pid':child.info['pid'],
                        'seconds':elapsed,'watch_exit':handshake.returncode,'watch':handshake.stdout.splitlines()}
                    assert handshake.returncode==0 and elapsed<16,'SOCKS owner handover exceeded the external 16-second deadline: '+handshake.stdout[-1600:]
                    pair=compare_first_dns(10+cycle,port)
                    measurements[f'socks_owner_first_dns_{cycle+1}']=pair
                    assert all(result['ok'] for result in pair.values()),'First DNS UDP comparison failed: '+str(pair)
                    first_dns_after_restart(10+cycle,True)
                    traffic('new-socks-owner-'+str(cycle))
                    assert ready(fixture)['pid']==worker,'Listener handover replaced the guard worker'
            finally:child.stop(True)
            command(fixture,'--request',path);live=ready(fixture)
            checks.append('socks-owner-pid-changes-recover-within-16-seconds')
            command(selected,'--probe','udp',67,'reserved-port-67')
            command(selected,'--probe','udp',546,'reserved-port-546')
            assert protected.count==0,'A generic DHCP port exclusion leaked selected traffic'
            checks.append('reserved-udp-ports-do-not-bypass')
            for cycle in range(3):
                pid=live['pid']
                recovery={'old_worker_pid':pid,'kill_requested_at_ms':time.time_ns()//1_000_000,'status_trace':[]}
                measurements[f'worker_restart_{cycle+1}']=recovery
                command('taskkill.exe','/PID',pid,'/F')
                recovery['kill_completed_at_ms']=time.time_ns()//1_000_000
                with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as reserve:
                    reserve.bind(('0.0.0.0',0));local_port=reserve.getsockname()[1]
                command(selected,'--probe','udp',53454,'st-fault-'+str(cycle),'send',local_port)
                # The closed selected socket's source port is now owned by a
                # direct process while old captured packets may still be queued.
                reuse=subprocess.Popen([str(other),'--probe','udp','53455','reused','send',str(local_port),'1500'],stdout=subprocess.PIPE,stderr=subprocess.PIPE)
                try:
                    live=ready(fixture,pid,recovery['status_trace'])
                    recovery['ready_observed_at_ms']=time.time_ns()//1_000_000
                    recovery['new_worker']=live
                    # Do not warm up the new UDP relay with traffic() first.
                    pair=compare_first_dns(30+cycle,socks.port,selected)
                    recovery['first_dns_after_ready']=pair
                    assert all(result['ok'] for result in pair.values()),'First DNS UDP after worker ready failed: '+str(recovery)
                    traffic('recovered-'+str(cycle))
                    assert reuse.wait(5)==0,'UDP source port could not be reused'
                finally:
                    if reuse.poll() is None:reuse.kill();reuse.wait(5)
                    reuse.stdout.close();reuse.stderr.close()
                checks.append('worker-crash-'+str(cycle+1))
            checks.append('queued-udp-port-reuse-after-crash')

            with ongoing_traffic(selected,measurements,'hung_worker_udp'):
                pid=live['pid'];resume=suspend_guard_process(pid,'ProxyBridge_CLI.exe');began=time.monotonic()
                try:
                    live=ready(fixture,pid)
                    measurements['hung_worker_ready_observed_ms']=round((time.monotonic()-began)*1000)
                finally:resume()
                traffic('hung-worker-recovered')
            checks.append('hung-worker-restarts-with-capture-retained')

            output=command('sc.exe','queryex','SecretTunnelGuardQa').stdout
            match=re.search(r'PID\s*:\s*(\d+)',output);assert match,'SCM PID unavailable'
            with ongoing_traffic(selected,measurements,'service_crash_udp'):
                command('taskkill.exe','/PID',int(match[1]),'/F')
                command(selected,'--probe','udp',53454,'st-owner-crash','send')
                live=ready(fixture,live['pid']);traffic('owner-recovered')
            checks.append('service-crash-and-scm-recovery')
            command('sc.exe','control','SecretTunnelGuardQa','128')
            live=ready(fixture,live['pid']);traffic('error-recovered');checks.append('service-error-and-scm-recovery')

            socks.stop()
            assert command(selected,'--probe','udp',53454,'st-no-socks',ok=False).returncode!=0
            assert protected.count==0 and not protected.error,'SOCKS failure leaked direct packets'
            checks.append('socks-down-blocks')
            before=direct.count;command(other,'--probe','udp',53455,'direct-no-socks','send')
            deadline=time.monotonic()+3
            while direct.count==before and time.monotonic()<deadline:time.sleep(.02)
            assert direct.count>before,'Unselected traffic depended on SOCKS'

            command(fixture,'--windows-guard-stop');assert not status(fixture)['active']
            before=protected.count;command(selected,'--probe','udp',53454,'released','send')
            deadline=time.monotonic()+3
            while protected.count==before and time.monotonic()<deadline:time.sleep(.02)
            assert protected.count>before,'Explicit release did not restore direct traffic'
            checks.append('explicit-stop-restores-direct')

            # A different executable cannot replace an active service. Idle
            # replacement uses a valid PE overlay to change only the image hash.
            replacement=root/'replacement.exe';shutil.copyfile(fixture,replacement)
            with replacement.open('ab') as out:out.write(b'ST_QA_UPDATE')
            command(fixture,'--request',path);live=ready(fixture)
            assert command(replacement,'--install',component,ok=False).returncode!=0
            assert ready(fixture)['pid']==live['pid']
            if installer_control:
                assert command(installer_control,'check-update',ok=False).returncode!=0
                assert command(installer_control,'uninstall','unexpected-path',ok=False).returncode!=0
                assert ready(fixture)['pid']==live['pid'],'Installer preflight changed active protection'
                checks.append('installer-rejects-active-update-without-changing-protection')
            command(fixture,'--windows-guard-stop');inactive(fixture)
            if installer_control:command(installer_control,'check-update')
            command(replacement,'--install',component);inactive(fixture)
            command(replacement,'--request',path);live=ready(replacement)
            command(replacement,'--windows-guard-stop');inactive(replacement)
            command(fixture,'--install',component);inactive(fixture)
            checks.append('active-update-rejected-idle-update-and-rollback')

            # A partial startup must not claim ready when the UDP relay failed.
            with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as reserved:
                reserved.setsockopt(socket.SOL_SOCKET,socket.SO_EXCLUSIVEADDRUSE,1)
                reserved.bind(('0.0.0.0',34011))
                assert command(fixture,'--request',path,ok=False).returncode!=0,'Failed UDP startup was marked ready'
                failed=status(fixture);assert failed['active'] and not failed['ready']
            live=ready(fixture);checks.append('failed-udp-bind-retains-capture-and-recovers')
            # SOCKS is intentionally still down: recovery is engine readiness,
            # not evidence that the remote tunnel is connected.
            assert command(selected,'--probe','udp',53454,'after-bind-no-socks',ok=False).returncode!=0
            command(fixture,'--windows-guard-stop');inactive(fixture)

            command('sc.exe','stop','SecretTunnelGuardQa')
            deadline=time.monotonic()+15
            while time.monotonic()<deadline:
                if re.search(r'STATE\s*:\s*1\b',command('sc.exe','query','SecretTunnelGuardQa').stdout):break
                time.sleep(.1)
            command('sc.exe','start','SecretTunnelGuardQa');inactive(fixture)
            checks.append('explicit-release-survives-service-restart')

            command(fixture,'--request',path);live=ready(fixture)
            output=command('sc.exe','queryex','SecretTunnelGuardQa').stdout
            owner=int(re.search(r'PID\s*:\s*(\d+)',output)[1])
            resume=suspend_guard_process(owner,'SecretTunnelGuard.exe');began=time.monotonic()
            try:command(fixture,'--windows-guard-stop',timeout=50)
            finally:resume()
            measurements['hung_service_explicit_release_ms']=round((time.monotonic()-began)*1000)
            command(fixture,'--install',component)
            inactive(fixture)
            assert not (Path(os.environ['ProgramFiles'])/'Secret Tunnel Guard QA'/'policy.json').exists()
            before=protected.count;command(selected,'--probe','udp',53454,'emergency-released','send')
            deadline=time.monotonic()+3
            while protected.count==before and time.monotonic()<deadline:time.sleep(.02)
            assert protected.count>before,'Emergency release did not restore direct packets'
            checks.append('hung-service-emergency-release-without-reactivation')
            if installer_control:
                command(installer_control,'check-update')
                command(fixture,'--request',path);ready(fixture)
                command(installer_control,'uninstall',timeout=50)
                assert command('sc.exe','query','SecretTunnelGuardQa',ok=False).returncode==1060,'Uninstall left the SCM service registered'
                assert not (Path(os.environ['ProgramFiles'])/'Secret Tunnel Guard QA'/'policy.json').exists()
                before=protected.count;command(selected,'--probe','udp',53454,'installer-released','send')
                deadline=time.monotonic()+3
                while protected.count==before and time.monotonic()<deadline:time.sleep(.02)
                assert protected.count>before,'Uninstall did not restore direct packets'
                command(installer_control,'check-update')
                checks.append('installer-uninstall-releases-active-guard-and-removes-service')
            else:command(fixture,'--uninstall')
            checks.append('service-uninstall')
            return {'status':'PASS','scenarios':checks,'protected_direct_before_explicit_stop':0,'unselected_positive_packets':direct.count,
                    'measurements':measurements,
                    'scope':'real SCM, production guard crate, native CLI/DLL and TCP/UDP helper processes; local fake SOCKS, no SSH server or physical Windows 10'}
    except BaseException as error:
        error.qa_measurements=measurements
        error.qa_scenarios=checks
        raise
    finally:
        try:command(fixture,'--uninstall',ok=False,timeout=60)
        finally:socks.stop();protected.stop();direct.stop()


if __name__=='__main__':
    if len(sys.argv)==3 and sys.argv[1]=='--socks-child':
        server=EchoSocks('st-service',port=int(sys.argv[2]))
        try:
            print(json.dumps({'status':'READY','pid':os.getpid(),'port':server.port,'udp_port':server.udp_port}),flush=True)
            sys.stdin.readline()
        finally:server.stop()
        raise SystemExit(0)
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--component',type=Path,required=True);parser.add_argument('--fixture',type=Path,required=True);parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--installer-control',type=Path,help='QA-feature helper only; never use the production helper in this fixture')
    args=parser.parse_args()
    if os.name!='nt':raise SystemExit('Windows required')
    result={'status':'FAIL'}
    try:result=run(args.component.resolve(),args.fixture.resolve(),args.installer_control.resolve() if args.installer_control else None)
    except BaseException as error:
        result.update(reason=str(error),measurements=getattr(error,'qa_measurements',{}),scenarios=getattr(error,'qa_scenarios',[]))
        raise
    finally:
        args.output.parent.mkdir(parents=True,exist_ok=True);args.output.write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result),flush=True)
