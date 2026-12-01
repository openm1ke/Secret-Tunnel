#!/usr/bin/env python3
"""Linux-only isolated agent I/O audit. Needs strace; measures pipes separately from disk."""
import argparse
import json
import os
import signal
from pathlib import Path
import queue
import socket
import struct
import subprocess
import threading
import time


def exact(stream, count):
    value = bytearray()
    while len(value) < count:
        part = stream.read(count-len(value))
        if not part:
            raise EOFError('Agent output ended')
        value.extend(part)
    return bytes(value)


def measure(binary, directory, seconds, syslog):
    directory.mkdir(parents=True, exist_ok=True)
    command = [str(binary), '--stdio-v3-diagnostics'] + (['--syslog-diagnostics'] if syslog else [])
    process = subprocess.Popen(['strace', '-f', '-yy', '-s', '128', '-e',
        'trace=openat,write,writev,pwrite64,fsync,fdatasync,sendto,sendmsg,sendmmsg,connect', '-o', str(directory/'strace.txt'), *command],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    lock=threading.Lock(); frames=queue.Queue(); stats=[]; stopped=threading.Event()
    def send(kind, flow, data=b''):
        with lock:
            process.stdin.write(struct.pack('!HBI',len(data)+5,kind,flow)+data);process.stdin.flush()
    def receive():
        try:
            while True:
                length=struct.unpack('!H',exact(process.stdout,2))[0]
                frame=exact(process.stdout,length); kind,flow=struct.unpack('!BI',frame[:5]);data=frame[5:]
                if kind==12:send(13,0,data)
                elif kind==10:stats.append(len(data))
                else:
                    if kind==5:send(8,flow,struct.pack('!II',len(data),1))
                    frames.put((kind,flow,data))
        except (EOFError,BrokenPipeError,ValueError):pass
        finally:stopped.set()
    def next_frame(kind,flow):
        deadline=time.monotonic()+8
        while time.monotonic()<deadline:
            value=frames.get(timeout=max(.01,deadline-time.monotonic()))
            if value[:2]==(kind,flow):return value[2]
        raise TimeoutError('No matching frame')
    def io(pid):
        return {key:int(value) for key,value in (row.split(':') for row in Path(f'/proc/{pid}/io').read_text().splitlines())}
    try:
        assert exact(process.stdout,20)[:8]==b'STMUX003'
        process.stdin.write(b'STMUX003'+struct.pack('!III',64,65536,32));process.stdin.flush()
        pids=Path(f'/proc/{process.pid}/task/{process.pid}/children').read_text().split()
        pid=next(int(p) for p in pids if str(binary).encode() in Path(f'/proc/{p}/cmdline').read_bytes())
        before=io(pid);reader=threading.Thread(target=receive,daemon=True);reader.start()
        with socket.socket() as tcp:
            tcp.bind(('127.0.0.1',0));tcp.listen();tcp.settimeout(8)
            target=b'\0\0\0\1\x7f\0\0\1'+struct.pack('!H',tcp.getsockname()[1])
            send(1,1,target);next_frame(3,1)
            with tcp.accept()[0] as peer:
                peer.settimeout(8);payload=b'A'*16384
                send(5,1,payload);value=bytearray()
                while len(value)<len(payload):value.extend(peer.recv(16384))
                assert value==payload;peer.sendall(value)
                result=bytearray()
                while len(result)<len(payload):result.extend(next_frame(5,1))
                assert result==payload;send(9,1)
        with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as udp:
            udp.bind(('127.0.0.1',0));udp.settimeout(8)
            target=b'\0\0\0\1\x7f\0\0\1'+struct.pack('!H',udp.getsockname()[1])
            send(2,3);next_frame(3,3)
            for i in range(8):
                payload=bytes([i])*1200;send(5,3,target+payload)
                data,address=udp.recvfrom(4096);assert data==payload;udp.sendto(data,address)
                assert next_frame(5,3)==target+payload
            send(9,3)
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            send(12,0,struct.pack('!Q',time.monotonic_ns()&((1<<64)-1)));time.sleep(1)
        after=io(pid)
        process.stdin.close();process.wait(timeout=8);reader.join(timeout=2)
        assert process.returncode==0,process.stderr.read().decode(errors='replace')
        trace=(directory/'strace.txt').read_text()
        sends=sum(any(call in row for call in ('sendto(','sendmsg(','sendmmsg(','write(','writev(')) and '<14>secret-tunnel-agent' in row for row in trace.splitlines())
        result={'binary':binary.name,'syslog_opt_in':syslog,'seconds':seconds,'pid':pid,
            'tcp_echo_bytes':16384,'udp_echo_packets':8,'stats_over_ssh':len(stats),
            'io_delta':{key:after[key]-before[key] for key in before},'syslog_datagrams':sends,
            'filesystem_sync_calls':sum('fsync(' in row or 'fdatasync(' in row or 'pwrite64(' in row for row in trace.splitlines())}
        assert result['stats_over_ssh']>0
        assert result['io_delta']['write_bytes']==0 and result['filesystem_sync_calls']==0
        (directory/'result.json').write_text(json.dumps(result,indent=2)+'\n')
        return result
    finally:
        if process.poll() is None:
            os.killpg(process.pid,signal.SIGTERM)
            try:process.wait(timeout=3)
            except subprocess.TimeoutExpired:os.killpg(process.pid,signal.SIGKILL);process.wait()


def main():
    parser=argparse.ArgumentParser();parser.add_argument('binary',type=Path);parser.add_argument('output',type=Path)
    parser.add_argument('--seconds',type=int,default=11);parser.add_argument('--syslog',action='store_true');args=parser.parse_args()
    assert 5<=args.seconds<=60
    print(json.dumps(measure(args.binary.resolve(),args.output,args.seconds,args.syslog)))

if __name__=='__main__':main()
