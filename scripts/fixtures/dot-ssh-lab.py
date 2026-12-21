#!/usr/bin/env python3
"""Loopback-only QA SSH server launching a real local agent, never a user's shell.
Run in a disposable venv with asyncssh==2.24.2. Generated keys are temporary.
"""
import argparse
import asyncio
import json
from pathlib import Path
import signal
import subprocess
import asyncssh

parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--directory',type=Path,required=True)
parser.add_argument('--agent',type=Path,required=True)
parser.add_argument('--port',type=int,default=18446)
args=parser.parse_args()
root=args.directory.resolve();root.mkdir(parents=True,exist_ok=True);root.chmod(0o700)
for name,phrase in [('host',''),('client','dot-fixture-only')]:
    path=root/name
    if not path.exists():
        subprocess.run(["cargo", "run", "--locked", "--manifest-path",
                        str(Path(__file__).resolve().parents[2]/"tunnel-core/Cargo.toml"),
                        "--example", "core_ssh", "--", "fixture", str(path)],
                       input=phrase.encode(), check=True, stdout=subprocess.DEVNULL)
public=asyncssh.read_public_key(root/'client.pub')
agent=args.agent.resolve()
class Server(asyncssh.SSHServer):
    def begin_auth(self,username):return True
    def public_key_auth_supported(self):return True
    def validate_public_key(self,username,key):return username=='fixture' and key==public

async def command(process):
    text=process.command or ''
    if text.endswith('--capabilities'):
        argv=['--capabilities']
    elif text.startswith('exec "$HOME/.local/bin/secret-tunnel-agent" '):
        argv=text.split('" ',1)[1].split()
        allowed={'--stdio-v3','--stdio-v3-flow-control','--stdio-v3-udp-config','--stdio-v3-qos','--stdio-v3-diagnostics','--elastic-tcp','--dns-config'}
        if not argv or any(value not in allowed for value in argv):process.exit(126);return
    else:process.exit(126);return
    child=await asyncio.create_subprocess_exec(str(agent),*argv,stdin=asyncio.subprocess.PIPE,stdout=asyncio.subprocess.PIPE,stderr=asyncio.subprocess.PIPE)
    async def pump(reader,writer,close=False):
        try:
            while data:=await reader.read(32768):writer.write(data);await writer.drain()
        except (BrokenPipeError,ConnectionError,asyncssh.Error):pass
        finally:
            if close:writer.close()
    incoming=asyncio.create_task(pump(process.stdin,child.stdin,True))
    outputs=[asyncio.create_task(pump(child.stdout,process.stdout)),asyncio.create_task(pump(child.stderr,process.stderr))]
    try:
        code=await child.wait();await asyncio.gather(*outputs);process.exit(code)
    finally:
        incoming.cancel()
        if child.returncode is None:child.kill();await child.wait()

async def main():
    server=await asyncssh.create_server(Server,'127.0.0.1',args.port,server_host_keys=[root/'host'],process_factory=command,encoding=None)
    host=asyncssh.read_private_key(root/'host')
    cfg={'host':'127.0.0.1','port':args.port,'user':'fixture','host_key_sha256':host.get_fingerprint(),'name':'DoT USB laboratory','check_agent':True,
         'dns':{'resolver':'1.1.1.1','domains':'selected','tls':{'server_name':'one.one.one.one','port':853}}}
    (root/'config.json').write_text(json.dumps(cfg));(root/'config.json').chmod(0o600)
    print('READY: disposable SSH + real agent, loopback only',flush=True)
    stopped=asyncio.Event();loop=asyncio.get_running_loop()
    for value in [signal.SIGTERM,signal.SIGINT]:loop.add_signal_handler(value,stopped.set)
    try:await asyncio.wait_for(stopped.wait(),900)
    except TimeoutError:pass
    finally:server.close();await server.wait_closed()
asyncio.run(main())
