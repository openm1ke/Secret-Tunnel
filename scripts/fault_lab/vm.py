"""Prepare only a newly created, mount-free Lima lab. No existing VM is selected."""
import base64
import functools
import shlex
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys

HERE = Path(__file__).resolve().parent


def lima(*args):
    return sp.check_output(["limactl", *args], text=True, cwd="/").strip()


@functools.cache
def tool():
    output = sp.check_output(["cargo", "build", "--locked", "--example", "core_ssh",
                              "--manifest-path", str(HERE.parents[1] / "tunnel-core/Cargo.toml"),
                              "--message-format=json"], text=True)
    return next(row["executable"] for row in map(json.loads, output.splitlines()) if row.get("executable"))


def remote(*args, pipe=False, env=None):
    info = context() if env is None else env
    return [tool(), "pipe" if pipe else "exec", "127.0.0.1", info["ST_LAB_PORT"],
            info["ST_LAB_USER"], info["ST_LAB_KEY"], info["ST_LAB_PIN"], shlex.join(args)]


def shell(*args):
    return sp.check_output(remote(*args), text=True, timeout=30).strip()


def bootstrap(home):
    # Lima provisions the VM. Trust only the new instance's own host key.
    public = (home/"lab/ssh.known_hosts").read_text().split()
    if len(public) != 3 or public[1] != "ssh-ed25519":
        raise RuntimeError("expected a single VM host key")
    digest = hashlib.sha256(base64.b64decode(public[2], validate=True)).digest()
    pin = "SHA256:" + base64.b64encode(digest).decode().rstrip("=")
    user, = [shlex.split(line)[1] for line in (home/"lab/ssh.config").read_text().splitlines()
             if line.strip().startswith("User ")]
    return dict(pin=pin, user=user)


def provision(agent):
    home = Path(os.environ["LIMA_HOME"]).resolve()
    info = bootstrap(home)
    (home/"lab.json").write_text(json.dumps(info))
    # Caller must own a fresh lab. Never replace an installed executable.
    shell("mkdir", "-p", ".local/bin")
    for path, dest in [(agent, ".local/bin/secret-tunnel-agent"), (HERE/"echo.py", "echo.py")]:
        with path.open("rb") as source:
            sp.run(remote("sh", "-ec",
                    f"set -C; umask 077; cat > {dest}; chmod 700 {dest}", pipe=True),
                   cwd="/", stdin=source, check=True)
    start_echo()
    info["digest"] = hashlib.sha256(agent.read_bytes()).hexdigest()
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
