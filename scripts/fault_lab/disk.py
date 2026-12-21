"""Throttle only the snapshot disk of this attempt via a private QMP socket."""
import json
import socket


def limit(path, iops):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(3)
        sock.connect(str(path))
        with sock.makefile("rb") as reader:
            def call(name, args):
                sock.sendall(json.dumps({"execute": name, "arguments": args}).encode()+b"\n")
                while True:
                    row = json.loads(reader.readline())
                    if "error" in row:
                        raise RuntimeError(row["error"]["desc"])
                    if "return" in row:
                        return
            json.loads(reader.readline())
            call("qmp_capabilities", {})
            call("block_set_io_throttle", dict(device="labdisk", bps=0, bps_rd=0, bps_wr=0,
                                                iops=0, iops_rd=iops, iops_wr=0))
