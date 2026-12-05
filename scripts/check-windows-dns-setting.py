#!/usr/bin/env python3
"""Exercise the production DNS setting transition on a disposable Windows VM."""
import argparse
import importlib.util
import json
from pathlib import Path
import queue
import secrets
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time

spec=importlib.util.spec_from_file_location('dns_proof',Path(__file__).with_name('check-windows-system-dns.py'))
proof=importlib.util.module_from_spec(spec)
spec.loader.exec_module(proof)

class Runtime:
    def __init__(self, executable, component, profile):
        self.child=subprocess.Popen([str(executable),str(component),str(profile)],stdin=subprocess.PIPE,
                                    stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
        self.messages=queue.Queue()
        def read():
            for line in self.child.stdout:
                text=line.decode(errors='replace').strip()
                if text.startswith('ST_DNS_RUNTIME_ERROR '): self.messages.put(RuntimeError(text))
                elif text.startswith('ST_DNS_RUNTIME '): self.messages.put(json.loads(text.split(' ',1)[1]))
            self.messages.put(RuntimeError('Runtime fixture exited before acknowledgement'))
        threading.Thread(target=read,daemon=True).start()
        self.initial=self.state()
    def state(self, command=None):
        if command:
            self.child.stdin.write((command+'\n').encode()); self.child.stdin.flush()
        result=self.messages.get(timeout=20)
        if isinstance(result,Exception): raise result
        return result

def direct_probe(observer,prefix):
    name=prefix+'-direct.test.'
    observer.watch('direct',name)
    question=b''.join(bytes([len(p)])+p.encode() for p in name.rstrip('.').split('.'))+b'\0'
    packet=struct.pack('!6H',5,0x100,1,0,0,0)+question+struct.pack('!HH',1,1)
    with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as client: client.sendto(packet,('203.0.113.53',53))
    deadline=time.monotonic()+3
    while not observer.counts['direct'] and time.monotonic()<deadline: time.sleep(.02)
    assert observer.counts['direct']>0 and not observer.error,'Direct DNS did not resume after applying off'
    return observer.counts['direct']

def run(component,executable):
    api=proof.WinDivert(component)
    expression=(proof.ROOT/'src-tauri/src/windows_dns_filter.txt').read_text().strip()
    prefix='st-setting-'+secrets.token_hex(4)
    server=proof.Socks(prefix)
    runtime=None
    observer=None
    checks=[]
    try:
        with tempfile.TemporaryDirectory(prefix='st-setting-') as tmp:
            selected_exe=Path(tmp)/'DnsRuntimeDummy.exe'
            shutil.copyfile(executable,selected_exe)
            profile=Path(tmp)/'test.pbprofile'
            value={'Version':'1.0','SecretTunnelSystemDns':True,
                'ProxyConfigs':[{'Id':1,'Type':'SOCKS5','Host':'127.0.0.1','Port':str(server.port),'SendDomainToProxy':False}],
                'ProxyRules':[{'Name':'Retained application rule','ProcessName':'DnsRuntimeDummy.exe','TargetHosts':'*','TargetPorts':'*','TargetDomains':'*','Protocol':'BOTH','Action':'PROXY','ProxyConfigId':1,'IsEnabled':True},
                              {'Name':'Other applications direct','ProcessName':'*','TargetHosts':'*','TargetPorts':'*','TargetDomains':'*','Protocol':'BOTH','Action':'DIRECT','IsEnabled':True}]}
            profile.write_text(json.dumps(value))
            runtime=Runtime(executable,component,profile)
            assert runtime.initial['running'] and runtime.initial['system_dns_protected']
            for cycle in range(3):
                # Disconnect SSH/SOCKS, retaining the actual production
                # redirector and DROP filter. No interception restart follows.
                port=server.port
                server.stop()
                result=runtime.state('tunnel-stop')
                assert result['running'] and result['system_dns_protected'],'Disconnect released the DNS filter or redirector'
                pid=result['pid']
                observer=proof.Observer(api,-2000,expression)
                for tcp in (False,True):
                    assert not proof.query(prefix+f'-ssh-off-{cycle}-{int(tcp)}.test.',tcp=tcp,timeout=3),'DNS unexpectedly answered without SOCKS'
                assert observer.count==0 and not observer.error,'DNS escaped after disconnect'
                server=proof.Socks(prefix,port=port)
                for tcp in (False,True):
                    assert proof.query(prefix+f'-ssh-returned-{cycle}-{int(tcp)}.test.',tcp=tcp),'DNS did not recover when SOCKS returned'
                result=runtime.state('status')
                assert result['pid']==pid and result['running'] and result['system_dns_protected'],'Reconnect replaced or lost the retained redirector'
                assert observer.count==0 and not observer.error,'Recovered DNS escaped'
                observer.stop();observer=None
                checks.append(f'disconnect-reconnect-retains-dns-{cycle+1}')
            for cycle in range(3):
                observer=proof.Observer(api,-2000,expression)
                assert proof.query(prefix+f'-on-{cycle}.test.'),'Protected DNS did not work'
                assert observer.count==0 and not observer.error,'Protected DNS escaped'
                result=runtime.state('off')
                assert not result['system_dns_protected'] and result['running'],'Off removed unrelated application rules'
                assert runtime.child.poll() is None,'Off closed the application'
                selected_name=prefix+f'-selected-after-off-{cycle}.test.'
                observer.watch('selected',selected_name)
                selected=subprocess.run([str(selected_exe),'--probe',selected_name],capture_output=True,timeout=8)
                assert selected.returncode==0 and b'PROBE_OK' in selected.stdout,'Selected application stopped using SOCKS after DNS off'
                assert observer.counts['selected']==0,'Selected application DNS went direct after the global guard was disabled'
                direct_prefix=prefix+f'-off-{cycle}'
                direct_probe(observer,direct_prefix)
                assert server.query_names.get(direct_prefix+'-direct.test',0)==0,'Disabled DNS was still proxied'
                observer.stop(); observer=None
                result=runtime.state('on')
                assert result['system_dns_protected'] and result['running']
                checks.append(f'on-off-on-{cycle+1}')
            # A crashed worker must not prevent an explicit settings disable.
            result=runtime.state('status')
            subprocess.run(['taskkill','/PID',str(result['pid']),'/F'],check=True,capture_output=True)
            result=runtime.state('status')
            deadline=time.monotonic()+5
            while result['running'] and time.monotonic()<deadline:
                time.sleep(.05)
                result=runtime.state('status')
            assert not result['running'] and result['system_dns_protected']
            result=runtime.state('off')
            assert not result['system_dns_protected'] and runtime.child.poll() is None
            observer=proof.Observer(api,-2000,expression)
            direct_probe(observer,prefix+'-dead-worker')
            observer.stop(); observer=None
            checks.append('off-after-worker-crash')
            proof.stop_cli(runtime.child); runtime=None
            value['ProxyRules']=value['ProxyRules'][1:]
            profile.write_text(json.dumps(value))
            runtime=Runtime(executable,component,profile)
            assert runtime.initial['system_dns_protected']
            result=runtime.state('off')
            assert not result['running'] and not result['system_dns_protected']
            assert runtime.child.poll() is None,'DNS-only off closed the application'
            observer=proof.Observer(api,-2000,expression)
            packets=direct_probe(observer,prefix+'-dns-only')
            result=runtime.state('on')
            assert not result['running'] and not result['system_dns_protected'],'Enabling without interception was not deferred'
            checks.extend(['dns-only-off-with-application-open','enable-deferred-without-interception'])
            return {'status':'PASS','scenarios':checks,'direct_probe_after_dns_only_off':packets,
                    'scope':'production RedirectState + guard + CLI; observation sinks stubbed, no Tauri UI or SSH'}
    finally:
        if runtime: proof.stop_cli(runtime.child)
        if observer: observer.stop()
        server.stop()

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--component',type=Path,required=True)
    parser.add_argument('--runtime',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    args=parser.parse_args()
    result={'status':'FAIL'}
    try: result=run(args.component.resolve(),args.runtime.resolve())
    except BaseException as error:
        result['reason']=str(error)
        raise
    finally:
        args.output.parent.mkdir(parents=True,exist_ok=True)
        args.output.write_text(json.dumps(result,indent=2)+'\n')
    print(json.dumps(result))
