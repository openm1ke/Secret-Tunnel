"""Prepare only a newly created, mount-free Lima lab. No existing VM is selected."""
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys

HERE = Path(__file__).resolve().parent


def lima(*args):
    return sp.check_output(["limactl", *args], text=True, cwd="/").strip()


def shell(*args):
    return lima("shell", "lab", "--", *args)


def provision(agent):
    home = Path(os.environ["LIMA_HOME"]).resolve()
    # Caller must own a fresh lab. Never replace an installed executable.
    shell("mkdir", "-p", ".local/bin")
    for path, dest in [(agent, ".local/bin/secret-tunnel-agent"), (HERE/"echo.py", "echo.py")]:
        with path.open("rb") as source:
            sp.run(["limactl", "shell", "lab", "--", "sh", "-ec",
                    f"set -C; umask 077; cat > {dest}; chmod 700 {dest}"],
                   cwd="/", stdin=source, check=True)
    start_echo()
    pin = shell("ssh-keygen", "-lf", "/etc/ssh/ssh_host_ed25519_key.pub").split()[1]
    info = dict(pin=pin, user=shell("id", "-un"),
                digest=hashlib.sha256(agent.read_bytes()).hexdigest())
    (home/"lab.json").write_text(json.dumps(info))


def start_echo():
    shell("sudo", "systemd-run", "--unit=st-echo", "--uid="+shell("id", "-un"),
          "/usr/bin/python3", shell("pwd")+"/echo.py")


def context():
    home = Path(os.environ["LIMA_HOME"]).resolve()
    info = json.loads((home/"lab.json").read_text())
    return dict(ST_LAB_KEY=str(home/"_config/user"), ST_LAB_PIN=info["pin"],
                ST_LAB_USER=info["user"], ST_LAB_PORT=lima("list", "lab", "--format", "{{.SSHLocalPort}}"))


if __name__ == "__main__":
    agent = Path(sys.argv[1]).resolve(strict=True)
    lab_home = Path(os.environ["LIMA_HOME"]).resolve()
    if lab_home == Path.home()/".lima":
        raise RuntimeError("an isolated LIMA_HOME is required")
    lab_home.mkdir(mode=0o700, exist_ok=False)
    sp.run(["limactl", "start", "-y", str(HERE/"lab.yaml")], check=True)
    provision(agent)
