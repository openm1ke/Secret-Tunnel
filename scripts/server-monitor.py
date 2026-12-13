#!/usr/bin/env python3
"""Read one bounded snapshot. No sudo, configuration writes or network package refresh."""
import json
import os
import pathlib
import re
import subprocess
import time

SCHEMA = 1


class Collector:
    def __init__(self, root=pathlib.Path("/"), run=None):
        self.root = root
        self.run = run or self.command

    def read(self, path):
        return (self.root / path.lstrip("/")).read_text(errors="replace")[:65536]

    @staticmethod
    def command(args):
        try:
            result = subprocess.run(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                    stderr=subprocess.DEVNULL, timeout=10 if args[0] == "apt" else 2,
                                    env=dict(os.environ, LC_ALL="C", LANG="C", SYSTEMD_PAGER="cat"))
            if len(result.stdout) > 32768:
                return -1, ""
            return result.returncode, result.stdout[:32768].decode(errors="replace")
        except (OSError, subprocess.TimeoutExpired):
            return -1, ""

    def cpu(self):
        # Linux includes guest time in user/nice already.
        values = [int(n) for n in self.read("/proc/stat").splitlines()[0].split()[1:9]]
        return sum(values), values[3] + (values[4] if len(values) > 4 else 0)

    def network(self):
        result = {}
        for line in self.read("/proc/net/dev").splitlines()[2:]:
            name, rest = line.split(":", 1)
            values = rest.split()
            if name.strip() != "lo":
                result[name.strip()] = (int(values[0]), int(values[8]))
        return result

    @staticmethod
    def delta(before, after, seconds):
        # A reset/hotplug is unknown, never a negative rate.
        if seconds <= 0 or before is None or after is None:
            return None
        return (after - before) / seconds if after >= before else None

    def service(self, names):
        # Exact units only; no logs, configuration files or host/IP details.
        for name in names:
            code, out = self.run(["systemctl", "show", "--no-pager", "--property=LoadState,ActiveState", name])
            fields = dict(line.split("=", 1) for line in out.splitlines() if "=" in line)
            if code == -1 or "LoadState" not in fields:
                return "unavailable"
            if fields.get("LoadState") == "not-found":
                continue
            if fields.get("LoadState") != "loaded":
                return "unavailable"
            state = fields.get("ActiveState")
            return state if state in ("active", "inactive", "failed", "activating", "deactivating") else "unavailable"
        return "not_installed"

    def updates(self):
        result = {"available": None, "security": None, "cache_at": None, "status": "unavailable"}
        # apt list reads the existing index only. It never refreshes that index.
        lists = self.root / "var/lib/apt/lists"
        if not lists.is_dir():
            return result
        files = [p for p in lists.iterdir() if p.is_file() and p.name.endswith(("InRelease", "Release", "Packages", ".lz4", ".xz"))]
        if not files:
            return result
        result["cache_at"] = int(min(p.stat().st_mtime for p in files))
        code, out = self.run(["apt", "-o", "Dir::Cache::pkgcache=", "-o", "Dir::Cache::srcpkgcache=", "list", "--upgradable"])
        if code != 0:
            return result
        packages = [s for s in out.splitlines() if re.match(r"^[A-Za-z0-9][A-Za-z0-9+.-]*(?::[A-Za-z0-9]+)?/", s)]
        result.update(available=len(packages),
                      security=sum(bool(re.search(r"(?:^|[,\s])[^,\s]*-security(?:[,\s]|$)", s.split(" ", 1)[0].split("/", 1)[-1])) for s in packages),
                      status="cached")
        return result

    def disk(self, path, label):
        try:
            v = os.statvfs(self.root / path.lstrip("/"))
            return {"scope": label, "total_bytes": v.f_blocks*v.f_frsize,
                    "free_bytes": v.f_bavail*v.f_frsize,
                    "free_inodes": v.f_favail if v.f_files else None,
                    "total_inodes": v.f_files or None}
        except OSError:
            return {"scope": label, "total_bytes": None, "free_bytes": None,
                    "free_inodes": None, "total_inodes": None}

    def collect(self, sample=0.35, check_updates=False):
        started = time.monotonic()
        result = {"schema": SCHEMA, "sampled_at": int(time.time()), "collection_ms": 0,
                  "os": None, "uptime_seconds": None, "cpu_percent": None,
                  "cpu_count": None, "load1": None, "memory_total": None,
                  "memory_available": None, "swap_total": None, "swap_free": None,
                  "rx_bytes_per_second": None, "tx_bytes_per_second": None,
                  "disks": [], "ssh": "unavailable", "fail2ban": "unavailable",
                  "sshd_jail": "unavailable", "banned": None, "agent_version": None,
                  "updates": {"available": None, "security": None, "cache_at": None, "checked_at": None, "status": "not_requested"}}
        def attempt(f, default=None):
            try:
                return f()
            except (OSError, ValueError, IndexError, KeyError):
                return default
        release = attempt(lambda: dict(s.split("=", 1) for s in self.read("/etc/os-release").splitlines() if "=" in s), {})
        result["os"] = release.get("PRETTY_NAME", "").strip('"')[:120] or None
        result["uptime_seconds"] = attempt(lambda: int(float(self.read("/proc/uptime").split()[0])))
        result["load1"] = attempt(lambda: float(self.read("/proc/loadavg").split()[0]))
        result["cpu_count"] = attempt(lambda: sum(bool(re.match(r"cpu\d+\s", s)) for s in self.read("/proc/stat").splitlines())) or None
        mem = attempt(lambda: dict((line.split(":")[0], int(line.split()[1])*1024) for line in self.read("/proc/meminfo").splitlines()), {})
        for key, name in [("memory_total", "MemTotal"), ("memory_available", "MemAvailable"), ("swap_total", "SwapTotal"), ("swap_free", "SwapFree")]:
            result[key] = mem.get(name)
        cpu1 = attempt(self.cpu)
        net1 = attempt(self.network)
        stamp = time.monotonic()
        time.sleep(sample)
        elapsed = time.monotonic() - stamp
        cpu2 = attempt(self.cpu)
        net2 = attempt(self.network)
        if cpu1 and cpu2 and cpu2[0] > cpu1[0] and cpu2[1] >= cpu1[1]:
            result["cpu_percent"] = max(0, min(100, 100*(1-(cpu2[1]-cpu1[1])/(cpu2[0]-cpu1[0]))))
        if net1 is not None and net2 is not None and set(net1) == set(net2):
            for i, key in [(0, "rx_bytes_per_second"), (1, "tx_bytes_per_second")]:
                deltas = [self.delta(net1[n][i], net2[n][i], elapsed) for n in net1]
                if all(n is not None for n in deltas):
                    result[key] = sum(deltas)
        result["disks"] = [self.disk("/", "root"), self.disk(str(pathlib.Path.home()), "home")]
        result["ssh"] = self.service(["ssh.service", "sshd.service"])
        result["fail2ban"] = self.service(["fail2ban.service"])
        code, out = self.run(["fail2ban-client", "status", "sshd"])
        if code == 0:
            match = re.search(r"Currently banned:\s*(\d+)", out)
            if match:
                result["sshd_jail"] = "active"
                result["banned"] = int(match[1])
        code, out = self.run([str(pathlib.Path.home()/".local/bin/secret-tunnel-agent"), "--version"])
        match = re.fullmatch(r"secret-tunnel-agent\s+(\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?)\s*", out)
        if code == 0 and match:
            result["agent_version"] = match[1]
        if check_updates:
            result["updates"] = attempt(self.updates, {"available": None, "security": None, "cache_at": None, "status": "unavailable"})
            result["updates"]["checked_at"] = int(time.time())
        result["collection_ms"] = int((time.monotonic()-started)*1000)
        return result


if __name__ == "__main__":
    print(json.dumps(Collector().collect(check_updates=globals().get("CHECK_UPDATES", False)), allow_nan=False, separators=(",", ":")))

