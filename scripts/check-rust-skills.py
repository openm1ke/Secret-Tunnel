#!/usr/bin/env python3
"""Verify reviewed project skill copies; updates require deliberate re-review."""
import hashlib
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
errors = []
lock = json.loads((ROOT/'tools/skills.lock.json').read_text(encoding='utf-8'))
for skill in lock['skills']:
    directory = ROOT/'.agents/skills'/skill['name']
    actual = {p.relative_to(directory).as_posix():hashlib.sha256(p.read_bytes()).hexdigest()
              for p in directory.rglob('*') if p.is_file() and not p.is_symlink()}
    if actual != skill['files']:
        errors.append(skill['name'] + ': reviewed files differ; re-review and update tools/skills.lock.json')
    if any(p.is_symlink() for p in directory.rglob('*')):
        errors.append(skill['name'] + ': unexpected symlink')
if errors:
    sys.exit('\n'.join(errors))
print(f'PASS: {len(lock["skills"])} reviewed Rust skill bundles match pinned copies')
