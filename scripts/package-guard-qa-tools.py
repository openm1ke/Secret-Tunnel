#!/usr/bin/env python3
"""Package public QA scripts only; never collect local settings or keys."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import zipfile

ROOT=Path(__file__).resolve().parents[1]
FILES={
    'guard-qa-key-copy.ps1':'scripts/guard-qa-key-copy.ps1',
    'guard-qa-udp-echo.py':'scripts/guard-qa-udp-echo.py',
    'check-windows-guard-service.py':'scripts/check-windows-guard-service.py',
    'check-windows-system-dns.py':'scripts/check-windows-system-dns.py',
    'README.md':'docs/WINDOWS-GUARD-FINAL-QA.md',
    'LICENSE.txt':'LICENSE',
}


def package(output):
    contents={name:(ROOT/source).read_bytes() for name,source in FILES.items()}
    revision=subprocess.run(['git','rev-parse','HEAD'],cwd=ROOT,capture_output=True,text=True,check=True).stdout.strip()
    contents['REVISION.txt']=(revision+'\n').encode()
    contents['SHA256SUMS.txt']=''.join(hashlib.sha256(data).hexdigest()+'  '+name+'\n' for name,data in sorted(contents.items())).encode()
    output.parent.mkdir(parents=True,exist_ok=True)
    with zipfile.ZipFile(output,'w',compression=zipfile.ZIP_DEFLATED) as archive:
        for name,data in sorted(contents.items()):archive.writestr(name,data)
    with zipfile.ZipFile(output) as archive:assert archive.testzip() is None
    print(hashlib.sha256(output.read_bytes()).hexdigest()+'  '+output.name)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output',type=Path,required=True)
    package(parser.parse_args().output)
