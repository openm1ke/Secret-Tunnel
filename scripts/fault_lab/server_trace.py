"""Optional server timeline on the throwaway image. Never export journal messages."""
import json
import subprocess as sp
import time

from vm import context, shell


def prepare_trace(home):
    context()
    public = shell("cat", "/etc/ssh/ssh_host_ed25519_key.pub").split()
    if public[0] != "ssh-ed25519":
        raise RuntimeError("unexpected host key")
    (home/"lab_known_hosts").write_text(f"stlab {public[0]} {public[1]}\n")
    shell("sudo", "sh", "-ec",
          "set -C; echo 'LogLevel DEBUG3' > /etc/ssh/sshd_config.d/00-stlab.conf; /usr/sbin/sshd -t")


def ssh(home, user, port, command):
    return sp.check_output([
        "ssh", "-F", "/dev/null", "-T", "-oBatchMode=yes", "-oIdentitiesOnly=yes",
        "-oIdentityAgent=none", "-oControlMaster=no", "-oStrictHostKeyChecking=yes",
        "-oHostKeyAlias=stlab", "-oGlobalKnownHostsFile=/dev/null",
        "-oUserKnownHostsFile="+str(home/"lab_known_hosts"), "-i", home/"_config/user",
        "-p", str(port), user+"@127.0.0.1", command
    ], timeout=15, text=True)


MARKS = {
    "Accepted publickey for ": "accepted",
    "send packet: type 52": "auth_success",
    "PAM: opening session": "pam_open",
    "pam_unix(sshd:session): session opened": "pam_unix",
    "PAM: establishing credentials": "pam_credentials",
    "Entering interactive session": "interactive",
    "receive packet: type 90": "open_read",
    "send packet: type 91": "confirm_sent",
    "Starting session: command": "command",
    "send packet: type 99": "exec_success",
}


def collect(home, user, port):
    # The collector itself is the last connection. Stop at its acceptance.
    logs = ssh(home, user, port, "sudo journalctl -b -t sshd -o json --no-pager")
    rows = []
    for line in logs.splitlines():
        item = json.loads(line)
        for pattern, stage in MARKS.items():
            if pattern in item["MESSAGE"]:
                rows.append((int(item["__MONOTONIC_TIMESTAMP"]), stage))
                break
    sessions = []
    for stamp, stage in rows:
        if stage == "accepted":
            sessions.append([])
            origin = stamp
        if sessions:
            sessions[-1].append([stage, stamp-origin])
    return sessions[:-1]


def reference(home, user, port):
    start = time.monotonic_ns()
    result = ssh(home, user, port, 'exec "$HOME/.local/bin/secret-tunnel-agent" --capabilities')
    if not json.loads(result).get("qos"):
        raise RuntimeError("invalid agent response")
    return (time.monotonic_ns()-start)//1000
