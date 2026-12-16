#!/usr/bin/env python3
import argparse,json,subprocess,tempfile,pathlib,statistics,os
p=argparse.ArgumentParser(description='Compare the public UDP codec API before/after core extraction; not a network benchmark.')
p.add_argument('--baseline',required=True,type=pathlib.Path)
p.add_argument('--candidate',type=pathlib.Path,default=pathlib.Path(__file__).resolve().parents[2])
p.add_argument('--output',type=pathlib.Path,required=True)
a=p.parse_args()
base=a.baseline.resolve()
new=a.candidate.resolve()
source=r'''
use secret_tunnel_core::udp_protocol::{encode_packet,parse_packet};
fn main(){
 let endpoint="203.0.113.1:443".parse().unwrap();let payload=vec![42u8;1200];
 let iterations=200000;let start=std::time::Instant::now();let mut check=0usize;
 for _ in 0..iterations {let packet=std::hint::black_box(encode_packet(endpoint,std::hint::black_box(&payload)).unwrap());let parsed=parse_packet(std::hint::black_box(&packet)).unwrap();check+=std::hint::black_box(parsed.payload.len());}
 assert_eq!(check,iterations*1200);println!("{}",start.elapsed().as_nanos() as f64/iterations as f64);
}
'''
env={**os.environ,'CARGO_TARGET_DIR':os.environ.get('CARGO_TARGET_DIR',str(base/'tunnel-core/target'))}
results={}
with tempfile.TemporaryDirectory(prefix='st-core-bench-') as tmp:
 for label,repo in [('baseline',base),('candidate',new)]:
  root=pathlib.Path(tmp)/label;(root/'src').mkdir(parents=True)
  (root/'src/main.rs').write_text(source)
  (root/'Cargo.toml').write_text('[package]\nname="core-boundary-bench"\nversion="0.0.0"\nedition="2021"\n[dependencies]\nsecret-tunnel-core={path='+json.dumps(str(repo/'tunnel-core'))+'}\n[profile.dev]\nopt-level=0\n[profile.dev.package.core-boundary-bench]\nopt-level=3\n')
  (root/'Cargo.lock').write_bytes((repo/'tunnel-core/Cargo.lock').read_bytes())
  p=subprocess.run(['cargo','build','--manifest-path',str(root/'Cargo.toml'),'--offline'],env=env,capture_output=True,text=True)
  if p.returncode:print(p.stderr);raise SystemExit(p.returncode)
  target=pathlib.Path(env['CARGO_TARGET_DIR'])/'debug/core-boundary-bench'
  binary=pathlib.Path(tmp)/('bench-'+label);binary.write_bytes(target.read_bytes());binary.chmod(0o700)
  results[label]={'binary':binary,'ns':[]}
 for n in range(7):
  for label in (['baseline','candidate'] if n%2==0 else ['candidate','baseline']):
   value=float(subprocess.check_output([str(results[label]['binary'])],text=True));results[label]['ns'].append(value)
 out={label:{'samples_ns':r['ns'],'median_ns':statistics.median(r['ns'])} for label,r in results.items()}
 out['candidate_over_baseline']=out['candidate']['median_ns']/out['baseline']['median_ns']
 out['scope']='SOCKS UDP codec, 200000 x 1200-byte encode/parse per sample, seven interleaved pairs. Debug dependencies, optimized harness; no SSH/network performance claim.'
 a.output.parent.mkdir(parents=True,exist_ok=True);a.output.write_text(json.dumps(out,indent=2)+'\n');print(json.dumps(out,indent=2))
