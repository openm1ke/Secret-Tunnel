#!/usr/bin/env python3
"""Read-only device QA: temporary SSH fixture, no profile/VPN/vault changes.
Start scripts/fixtures/dot-ssh-lab.py first. USB reverse routes SSH to the Mac;
this validates the phone engine and actual agent DoT, not mobile/Wi-Fi routing.
"""
import argparse,hashlib,json,os,subprocess
from pathlib import Path
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--serial',required=True)
parser.add_argument('--fixture',type=Path,required=True)
parser.add_argument('--agent-platform',choices=['macos','ubuntu'],default='macos')
a=parser.parse_args();root=Path(__file__).resolve().parents[1]
adb=Path(os.environ.get('ANDROID_HOME',Path.home()/'Library/Android/sdk'))/'platform-tools/adb'
app='dev.secrettunnel.android.testbuild';out=root/'artifacts/dot-key-trust';out.mkdir(parents=True,exist_ok=True)
def command(*args,input=None,timeout=60):
 return subprocess.run([str(adb),'-s',a.serial,*args],input=input,check=True,capture_output=True,timeout=timeout).stdout
def preferences():
 data=command('exec-out','run-as',app,'sh','-c',"'for f in shared_prefs/*.xml; do [ ! -f \"$f\" ] || cat \"$f\"; done'")
 return hashlib.sha256(data).hexdigest()
assert not command('shell','dumpsys','activity','services',app).decode().count('TunnelVpnService'), 'A test VPN is active; leave it untouched'
before=preferences()
for path in ['android/app/build/outputs/apk/mobile/debug/app-mobile-debug.apk','android/app/build/outputs/apk/androidTest/mobile/debug/app-mobile-debug-androidTest.apk']:
 command('install','-r',str(root/path))
cfg=json.loads((a.fixture/'config.json').read_text());port=str(cfg['port'])
command('reverse','tcp:'+port,'tcp:'+port)
try:
 for source,name in [(a.fixture/'config.json','dot-qa-config.json'),(a.fixture/'client','dot-qa-client.key')]:
  command('shell','run-as',app,'sh','-c',"'cat > files/"+name+"'",input=source.read_bytes())
 raw=command('shell','am','instrument','-w','-e','class','dev.secrettunnel.android.DotDeviceTest','-e','runDotLab','true',app+'.test/androidx.test.runner.AndroidJUnitRunner',timeout=90)
 (out/'realme-dot-instrumentation.txt').write_bytes(raw)
 assert b'OK (1 test)' in raw and b'FAILURES' not in raw, 'See instrumentation report'
 result=json.loads(command('exec-out','run-as',app,'cat','files/dot-qa-result.json'))
 result['preferences_unchanged']=preferences()==before
 assert result['preferences_unchanged']
 result['agent_platform']=a.agent_platform
 result['scope']='Phone SSH over USB to Mac laboratory; '+('local Mac agent' if a.agent_platform=='macos' else 'Lima SSH to Ubuntu x86_64 agent')+'; no device VPN/TUN or production VPS change'
 (out/'realme-dot-result.json').write_text(json.dumps(result,indent=2)+'\n')
 print('PASS: encrypted SSH key, real SSH/agent DoT, wrong TLS name rejected, recovery; preferences unchanged')
finally:
 command('shell','run-as',app,'rm','-f','files/dot-qa-config.json','files/dot-qa-client.key','files/dot-qa-result.json')
 command('reverse','--remove','tcp:'+port)
