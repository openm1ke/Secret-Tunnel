"""Offline Windows probe. Input is a clean local checkout of the pinned ProxyBridge."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[3]
PIN = "cb897b017a88a142ec803c3af138b0ad75c2ae12"


def section(path, start, end):
    source = path.read_text(encoding="utf-8-sig")
    begin = source.index(start)
    return source[begin:source.index(end, begin)]


def run(checkout, tmp):
    git = ["git", "-C", str(checkout)]
    if subprocess.check_output(git + ["rev-parse", "HEAD"], text=True).strip() != PIN:
        raise SystemExit(f"Expected ProxyBridge {PIN}")
    if subprocess.check_output(git + ["status", "--porcelain", "--", "Windows/src"]):
        raise SystemExit("Expected a clean Windows/src")
    src = tmp / "patched"
    shutil.copytree(checkout / "Windows" / "src", src)
    for name in ("domain-engine", "windows-dns", "windows-capture", "windows-strict", "windows-udp"):
        subprocess.run([sys.executable, ROOT / "scripts" / f"patch-{name}.py", src], check=True)

    # Compile only the production lookup and tracking routines. No WinDivert DLL or service.
    h = src / "pb_internal.h"
    ct = src / "pb_conntrack.c"
    udp = src / "st_udp_flows.h"
    parts = [
        section(h, "#define CONNECTION_HASH_SIZE ", "\n"),
        section(h, "#define UDP_REEVAL_IDLE_MS ", "\n"),
        section(h, "typedef struct CONNECTION_INFO {", "} CONNECTION_INFO;") + "} CONNECTION_INFO;",
        "static SRWLOCK lock = SRWLOCK_INIT;",
        "static CONNECTION_INFO *connection_hash_table[CONNECTION_HASH_SIZE];",
        "static CONNECTION_INFO *connection_rev_table[CONNECTION_HASH_SIZE];",
        section(ct, "__declspec(align(8)) static volatile LONG64 st_generation", "BOOL get_connection_full_v6("),
        section(ct, "BOOL get_connection_full_v6_x(", "BOOL find_v6_udp_sender("),
        section(ct, "BOOL udp_flow_validate(", "#define UDP_DIRECT_SLOTS"),
        section(ct, "BOOL get_connection(", "BOOL get_connection_full("),
        section(udp, "typedef struct ST_UDP_KEY", "typedef struct ST_UDP_PACKET"),
        section(udp, "static BOOL st_udp_key(", "static void st_udp_close("),
        "static char *g_pidtbl_buf; static DWORD g_pidtbl_cap;",
        section(src / "pb_process.c", "void *pidtbl_reserve(", "DWORD get_process_id_from_connection("),
        (src / "st_strict_owner.h").read_text(encoding="utf-8"),
    ]
    (tmp / "probe_impl.h").write_text("\n".join(parts), encoding="utf-8")
    subprocess.run(["cl.exe", "/nologo", "/O2", "/utf-8", "/I.", Path(__file__).with_suffix(".c").resolve(),
                    "/link", "iphlpapi.lib", "ws2_32.lib"], cwd=tmp, check=True)
    subprocess.run([tmp / "probe.exe"], cwd=tmp, check=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        run(Path(sys.argv[1]).resolve(), Path(work))
