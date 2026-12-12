#!/usr/bin/env python3
"""Check approved dependency versions, then optionally audit every production lock."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def version_errors(packages, approved, label):
    errors = []
    for name, wanted in approved.items():
        versions = {p["version"] for p in packages if p["name"] == name}
        if versions and versions != {wanted}:
            errors.append(f"{label}: {name} has {sorted(versions)}, expected only {wanted}")
    return errors


def desktop_release_crates():
    # Cargo.lock also resolves Unix dependencies of Windows-only crates.
    # Verify the actual release graphs before accepting a lockfile-only warning.
    result = set()
    for target in ("x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin"):
        graph = subprocess.check_output([
            "cargo", "tree", "--manifest-path", str(ROOT / "src-tauri/Cargo.toml"),
            "--target", target, "--features", "desktop-files", "--locked",
            "--edges", "normal,build", "--prefix", "none", "--format", "{p}",
        ], text=True, timeout=180)
        names = {line.split()[0] for line in graph.splitlines() if line.strip()}
        if not {"secret-tunnel", "secret-tunnel-files"} <= names:
            raise RuntimeError(f"Missing desktop release graph for {target}")
        result.update(names)
    return result


def audit_errors(report, policy, label, release_crates=None):
    errors = []
    # Exemptions apply only to advisory warnings, never vulnerabilities.
    for item in report.get("vulnerabilities", {}).get("list", []):
        errors.append(f"{label}: {item['advisory']['id']} {item['package']['name']} {item['package']['version']}")
    for kind, warnings in report.get("warnings", {}).items():
        for item in warnings:
            advisory = item.get("advisory") or {}
            package = item.get("package") or {}
            allowed = policy.get("allowed_warnings", {}).get(advisory.get("id"), {})
            if allowed.get("desktop_lock_only") and (
                label != "src-tauri/Cargo.lock" or release_crates is None
                or package.get("name") in release_crates
            ):
                allowed = {}
            if not (allowed.get("package") == package.get("name")
                    and allowed.get("version") == package.get("version")
                    and allowed.get("kind") == kind and allowed.get("reason")):
                errors.append(f"{label}: unreviewed {kind}: {advisory.get('id')} {package.get('name')} {package.get('version')}")
    return errors


def check_pins(root, policy):
    errors = []
    rust = tomllib.loads((root / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    if rust != policy["rust_toolchain"]:
        errors.append(f"Rust toolchain: {rust}, expected {policy['rust_toolchain']}")
    for path in (root / ".github/workflows").glob("*.yml"):
        workflow = path.read_text()
        for action in re.finditer(r"^([ ]*)- uses: dtolnay/rust-toolchain@(\S+)([\s\S]*?)(?=^\1- |\Z)", workflow, re.M):
            override = re.search(r"^[ ]+toolchain: ['\"]?([0-9.]+)", action[3], re.M)
            toolchain = override[1] if override else action[2]
            if toolchain != rust:
                errors.append(f"{path.name}: Rust action {toolchain}, expected {rust}")
        for node in re.findall(r"node-version: ['\"]?(\d+)", workflow):
            if int(node) != policy["node_major"]:
                errors.append(f"{path.name}: Node {node}, expected {policy['node_major']}")
    for lockfile in policy["lockfiles"]:
        packages = tomllib.loads((root / lockfile).read_text())["package"]
        errors.extend(version_errors(packages, policy["shared_versions"], lockfile))
        if lockfile == "src-tauri/Cargo.lock":
            errors.extend(version_errors(packages, policy["tauri"], lockfile))
    for manifest in ["src-tauri/Cargo.toml", "tunnel-core/Cargo.toml", "android/native/Cargo.toml"]:
        dependency = tomllib.loads((root / manifest).read_text())["dependencies"]["russh"]["version"]
        if dependency != "=" + policy["shared_versions"]["russh"]:
            errors.append(f"{manifest}: pin russh to the reviewed exact version")
    npm = json.loads((root / "package-lock.json").read_text())["packages"]
    package = json.loads((root / "package.json").read_text())
    declared = {**package["dependencies"], **package["devDependencies"]}
    for name, wanted in policy["npm"].items():
        if declared.get(name) != wanted or npm.get("node_modules/" + name, {}).get("version") != wanted:
            errors.append(f"npm: {name} must be pinned and locked to {wanted}")
    android = policy["android"]
    build = (root / "android/build.gradle.kts").read_text()
    if f'version "{android["agp"]}"' not in build or f'kotlin-gradle-plugin:{android["kotlin"]}' not in build:
        errors.append("Android: AGP/Kotlin versions do not match the reviewed combination")
    wrapper = (root / "android/gradle/wrapper/gradle-wrapper.properties").read_text()
    if f'gradle-{android["gradle"]}-bin.zip' not in wrapper or f'distributionSha256Sum={android["gradle_sha256"]}' not in wrapper:
        errors.append("Android: Gradle distribution or checksum differs from the reviewed version")
    return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--audit", action="store_true", help="Requires cargo-audit 0.23.0")
    parser.add_argument("--audit-command", default="cargo-audit")
    parser.add_argument("--db", help="Optional RustSec database directory")
    args = parser.parse_args()
    policy = json.loads((ROOT / "scripts/dependency-policy.json").read_text())
    errors = check_pins(ROOT, policy)
    if args.audit:
        release_crates = desktop_release_crates()
        for index, lockfile in enumerate(policy["lockfiles"]):
            command = [args.audit_command, "audit", "--file", str(ROOT / lockfile), "--json"]
            if args.db:
                command += ["--db", args.db]
            if index:
                command += ["--no-fetch"]
            result = subprocess.run(command, capture_output=True, text=True, timeout=180)
            try:
                report = json.loads(result.stdout)
            except ValueError:
                errors.append(f"{lockfile}: audit failed: {result.stderr[-1000:]}")
                continue
            if "vulnerabilities" not in report:
                errors.append(f"{lockfile}: invalid audit result")
                continue
            failures = audit_errors(report, policy, lockfile, release_crates)
            if result.returncode != 0 and not report.get("vulnerabilities", {}).get("list"):
                failures.append(f"{lockfile}: audit exited with {result.returncode}")
            errors.extend(failures)
            print(f"{'FAIL' if failures else 'PASS'} audit: {lockfile}", flush=True)
    if errors:
        sys.exit("\n".join(errors))
    print("PASS: shared SSH/crypto versions, Tauri and build toolchain pins")


if __name__ == "__main__":
    main()
