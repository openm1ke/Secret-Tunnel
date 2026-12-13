"""Smoke-test the Linux archive just built by CI, before signing it."""
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def main(archive, version):
    spec = importlib.util.spec_from_file_location(
        "share_setup", Path(__file__).resolve().parents[1] / "setup-share.py")
    share = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(share)
    raw = archive.read_bytes()
    files = share.read_package(io.BytesIO(raw), hashlib.sha256(raw).hexdigest())
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp)
        binary = base / share.BIN
        binary.write_bytes(files["share/" + share.BIN])
        binary.chmod(0o700)
        expected = "secret-tunnel-agent " + version
        assert subprocess.check_output([binary, "--version"], text=True).strip() == expected
        with tarfile.open(archive, mode="r:gz") as tar:
            for name in ("secret-tunnel-agent-linux-x86_64", "secret-tunnel-agent.sha256",
                         "setup-file-services.py", "test_echo.py", "install-server-agent.sh"):
                member = tar.getmember("./" + name)
                assert member.isreg()
                (base / name).write_bytes(tar.extractfile(member).read())
        home = base / "isolated-home"
        home.mkdir(mode=0o700)
        config = home / ".config/secret-tunnel"
        def install(files):
            env = dict(os.environ, HOME=str(home), ST_AGENT_SETUP_FILES=str(int(files)))
            env.pop("ST_AGENT_INSTALL_DIR", None)
            return subprocess.check_output(["sh", "install-server-agent.sh"], env=env, cwd=base,
                                           timeout=60, text=True)
        def report(output):
            return json.loads(next(line for line in output.splitlines() if line.startswith('{"drive":')))
        install(False)
        assert not config.exists()
        agent = home / ".local/bin/secret-tunnel-agent"
        assert subprocess.check_output([agent, "--version"], text=True).strip() == expected
        # A temporary HOME has no user systemd instance. Drive must still work.
        state = report(install(True))
        assert state == dict(drive=True, download=True, worker=False, detail="external"), state
        store = config / "file-store.json"
        assert json.loads((config / "file-store-auto.json").read_bytes()) == json.loads(store.read_bytes())
        quota = b'{"bytes":33554432,"objects":24}'
        store.write_bytes(quota)
        (config / "download.json").unlink()
        assert report(install(True)) == state
        assert (config / "download.json").is_file() and store.read_bytes() == quota
        assert not (home / ".config/systemd").exists()
        assert not (home / ".local/bin/secret-tunnel-share").exists()
        print("PASS packaged agent opt-out, same-build Drive repair, isolated user, Share binary and assets")


if __name__ == "__main__":
    main(Path(sys.argv[1]), sys.argv[2])
