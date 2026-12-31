"""Measure returned navigation text, not model reasoning or billed usage."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tiktoken

# Task, old area, path, two required symbols, shared check.
CASES = [
 ('TCP upload latency','mux','stream-mux/src/tcp_flight.rs','DeliveryRate','rollback','mux'),
 ('UDP priority','mux','stream-mux/src/scheduler.rs','Scheduler','interactive','agent'),
 ('TCP delivery credit','mux','stream-mux/src/tcp_flight.rs','TcpFlight','acknowledge','mux'),
 ('SSH stall','mux','stream-mux/src/heartbeat.rs','Heartbeat','stalled','core'),
 ('SSH jump route','ssh','tunnel-core/src/embedded_ssh.rs','connect_route_startup','route_handshake_observed','core'),
 ('DNS resolver','dns','udp-agent/src/dns.rs','Resolver','lookup','agent'),
 ('Android VPN','mobile','android/app/src/main/java/dev/secrettunnel/android/TunnelVpnService.kt','TunnelVpnService','startPacketEngine','android'),
 ('iOS packet tunnel','mobile','ios/PacketTunnel/PacketTunnelProvider.swift','PacketTunnelProvider','startTunnel','ios'),
 ('macOS Guardian','interception','src-tauri/src/macos_redirect.rs','guardian_if_requested','supervise_cli','desktop'),
 ('Windows Guard','interception','src-tauri/src/app_redirect.rs','guard_profile','route_all_apps','desktop'),
 ('sleep recovery','recovery','tunnel-core/src/recovery_policy.rs','WakeState','RetryState','core'),
 ('TCP relay buffers','mux','stream-mux/src/relay.rs','relay','alternating_reads_return_all_credits_and_keep_reverse_half_open','mux'),
]

def run(tool, *args):
    command = ['python3', 'scripts/'+tool+'.py', *args]
    result = subprocess.run(command, encoding='utf-8', capture_output=True, check=True)
    if 'Graphify unavailable' in result.stderr:
        raise RuntimeError(result.stderr)
    return result.stdout

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('stage', choices=['before','after'])
    parser.add_argument('out',type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True,exist_ok=True)
    os.environ.pop('VIRTUAL_ENV', None)
    if os.environ.get('CI') or os.environ.get('ST_CODEGRAPH') == 'off':
        parser.error('Benchmark requires the local graph enabled')
    enc = tiktoken.get_encoding('o200k_base')
    stats = {}
    expected = json.loads(Path('scripts/dev-map.json').read_text(encoding='utf-8'))
    for i,(task,area,path,first,second,check) in enumerate(CASES):
        if args.stage == 'before':
            minimal = run('dev','context',area)
            for name in (first,second):
                if not any(path+':' in l and l.endswith(name) for l in minimal.splitlines()):
                    minimal += run('dev','symbols',name,'--path',path)
            outputs = {'minimal':minimal,'before':minimal + run('codegraph','query',path+'::'+first)}
        else:
            compact = run('dev','investigate',task)
            commands = run('dev','investigate',task,'--commands')
            outputs = {'after':compact, 'commands':commands}
        stats[task] = {}
        for variant, data in outputs.items():
            (args.out/f'{i:02}-{variant}.txt').write_text(data,encoding='utf-8')
            for name in (first,second):
                assert any(l.strip().startswith(path+':') and re.search(r'\b'+name+r'\b',l)
                           for l in data.splitlines()), (task,name)
            assert re.search(r'\b'+check+r'\b',data), task
            for cid in expected['areas'][area]['checks']:
                required = cid if variant == 'after' else expected['checks'][cid]
                assert required in data, (task,cid)
            assert 'Output capped' not in data or variant == 'before', task
            stats[task][variant] = len(enc.encode_ordinary(data))
    (args.out/(args.stage+'.json')).write_text(json.dumps(stats,indent=2),encoding='utf-8')
    print({v:sum(row[v] for row in stats.values()) for v in outputs})
if __name__ == '__main__':
    main()
