"""Compile the real NSIS hooks; on Windows exercise native sharing violations.

Run after scripts/prepare-windows-bundler.py on Windows. No driver is loaded:
CreateFileW holds a read-only shared handle, reproducing the installer's denied
write while still allowing the loaded driver's contents to be read.
"""
import ctypes
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
WINDOWS = os.name == "nt"
PAYLOAD = bytes(range(256)) * 512


class WindowsInstallerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.work = tempfile.TemporaryDirectory(prefix="st-installer-")
        cls.addClassCleanup(cls.work.cleanup)
        cls.workdir = Path(cls.work.name)
        # An existing compiled fixture also lets a Mac compile and a VM run it.
        prebuilt = os.environ.get("ST_NSIS_TEST_FIXTURE")
        if prebuilt:
            cls.installer = Path(prebuilt)
            if not cls.installer.is_file():
                raise RuntimeError(f"Missing NSIS test fixture: {cls.installer}")
            return
        pinned = ROOT / "src-tauri/target/.tauri/NSIS/makensis.exe"
        compiler = str(pinned) if WINDOWS and pinned.is_file() else shutil.which("makensis")
        if not compiler:
            if WINDOWS:
                raise RuntimeError("Run scripts/prepare-windows-bundler.py before testing")
            raise unittest.SkipTest("NSIS compiler not installed")
        cls.installer = cls.workdir / "fixture.exe"
        control = cls.workdir / "control.exe"
        result = subprocess.run([
            compiler, "-V2", f"-DST_CONTROL_OUTPUT={control}",
            str(ROOT / "scripts/fixtures/windows-installer-control-fixture.nsi"),
        ], capture_output=True, text=True, timeout=60)
        if result.returncode:
            raise RuntimeError(result.stdout + result.stderr)
        driver = cls.workdir / "driver.sys"
        app = cls.workdir / "app.txt"
        driver.write_bytes(PAYLOAD)
        app.write_bytes(b"new app")
        result = subprocess.run([
            compiler, "-V2", f"-DST_DRIVER_SOURCE={driver}",
            f"-DST_GUARD_CONTROL_SOURCE={control}",
            f"-DST_HOOK_SOURCE={ROOT / 'src-tauri/windows/installer-hooks.nsh'}",
            f"-DST_APP_SOURCE={app}", f"-DST_FIXTURE_OUTPUT={cls.installer}",
            str(ROOT / "scripts/fixtures/windows-installer-fixture.nsi"),
        ], capture_output=True, text=True, timeout=60)
        if result.returncode:
            raise RuntimeError(result.stdout + result.stderr)

    def test_fixture_compiles(self):
        self.assertTrue(self.installer.is_file())

    @unittest.skipUnless(WINDOWS, "Windows native installer performance required")
    def test_block_comparison_performance_and_timeout(self):
        compiler = ROOT / "src-tauri/target/.tauri/NSIS/makensis.exe"
        if not compiler.is_file():
            self.skipTest("Pinned NSIS compiler is required for the performance fixtures")
        results = {}
        with tempfile.TemporaryDirectory(prefix="st-install-bench-") as temporary:
            work = Path(temporary)
            app = work / "app.txt"
            app.write_bytes(b"new app")
            kernel = ctypes.WinDLL("kernel32", use_last_error=True)
            import ctypes.wintypes as wt
            kernel.CreateFileW.argtypes = [wt.LPCWSTR,wt.DWORD,wt.DWORD,wt.LPVOID,wt.DWORD,wt.DWORD,wt.HANDLE]
            kernel.CreateFileW.restype = wt.HANDLE
            kernel.CloseHandle.argtypes = [wt.HANDLE]

            def measure(label, hook, size, budget=None, expected=0):
                payload = bytes(range(256)) * (size // 256)
                source = work / (label + ".sys")
                source.write_bytes(payload)
                installer = work / (label + ".exe")
                options = [str(compiler),"-V2",f"-DST_DRIVER_SOURCE={source}",
                           f"-DST_HOOK_SOURCE={hook}",f"-DST_APP_SOURCE={app}",f"-DST_FIXTURE_OUTPUT={installer}"]
                if budget is not None:
                    options.append(f"-DST_DRIVER_COMPARE_BUDGET_MS={budget}")
                compiled = subprocess.run(options+[str(ROOT / "scripts/fixtures/windows-installer-fixture.nsi")],
                                          capture_output=True,text=True,timeout=60)
                self.assertEqual(compiled.returncode,0,compiled.stdout+compiled.stderr)
                target = work / label
                driver = target / "tools/proxybridge/WinDivert64.sys"
                driver.parent.mkdir(parents=True)
                driver.write_bytes(payload)
                before = driver.stat().st_mtime_ns
                marker = target / "app-marker.txt"
                marker.write_bytes(b"old app")
                handle = kernel.CreateFileW(str(driver),0x80000000,1,None,3,0x80,None)
                self.assertNotEqual(handle,wt.HANDLE(-1).value)
                try:
                    started = time.monotonic()
                    command = subprocess.list2cmdline([str(installer),"/S"])+f" /D={target}"
                    outcome = subprocess.run(command,timeout=30)
                    elapsed = time.monotonic()-started
                    self.assertEqual(outcome.returncode,expected,label)
                    self.assertEqual(driver.stat().st_mtime_ns,before)
                    self.assertEqual(driver.read_bytes(),payload)
                    self.assertEqual(marker.read_bytes(),b"new app" if expected==0 else b"old app")
                    results[label] = {"bytes":size,"seconds":round(elapsed,3),"exit_code":outcome.returncode}
                    return elapsed
                finally:
                    kernel.CloseHandle(handle)

            hook = ROOT / "src-tauri/windows/installer-hooks.nsh"
            baseline = os.environ.get("ST_NSIS_BASELINE_HOOK")
            if baseline:
                measure("bytewise-128k",Path(baseline),128*1024)
            measure("blocks-128k",hook,128*1024)
            elapsed = measure("blocks-8m",hook,8*1024*1024)
            self.assertLess(elapsed,8,"Block comparison should not stall on an 8 MiB locked driver")
            measure("comparison-deadline",hook,128*1024,budget=0,expected=2)
        output = os.environ.get("ST_INSTALLER_BENCHMARK_PATH")
        if output:
            path = Path(output)
            path.parent.mkdir(parents=True,exist_ok=True)
            path.write_text(json.dumps(results,indent=2)+"\n")
        print("Installer comparison timings: "+json.dumps(results),flush=True)

    @unittest.skipUnless(WINDOWS, "Windows file sharing semantics required")
    def test_driver_install_and_reinstall(self):
        with tempfile.TemporaryDirectory(prefix="st-install-") as tmp:
            # Spaces and non-ASCII paths also occur in real per-user installs.
            directory = Path(tmp) / "Приложение with spaces"
            driver = directory / "tools/proxybridge/WinDivert64.sys"
            marker = directory / "app-marker.txt"

            def install(expected=0):
                started = time.monotonic()
                # NSIS treats the unquoted tail after /D= as the install path.
                command = subprocess.list2cmdline([str(self.installer), "/S"])
                result = subprocess.run(command + f" /D={directory}", timeout=30)
                self.assertEqual(result.returncode, expected)
                return time.monotonic() - started

            def uninstall(update=False):
                args = [str(directory / "uninstall.exe"), "/S"]
                if update:
                    args.append("/UPDATE")
                # Run in place and wait for the actual uninstaller, not its launcher.
                command = subprocess.list2cmdline(args) + f" _?={directory}"
                result = subprocess.run(command, timeout=30)
                self.assertEqual(result.returncode, 0)
                self.assertFalse(marker.exists())

            with self.subTest("fresh install"):
                install()
                self.assertEqual(driver.read_bytes(), PAYLOAD)
                self.assertEqual(marker.read_bytes(), b"new app")

            import ctypes.wintypes as wt
            kernel = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel.CreateFileW.argtypes = [wt.LPCWSTR, wt.DWORD, wt.DWORD,
                                          wt.LPVOID, wt.DWORD, wt.DWORD, wt.HANDLE]
            kernel.CreateFileW.restype = wt.HANDLE
            kernel.CloseHandle.argtypes = [wt.HANDLE]
            kernel.CloseHandle.restype = wt.BOOL

            def locked(share_read=True):
                # GENERIC_READ, FILE_SHARE_READ, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL.
                handle = kernel.CreateFileW(str(driver), 0x80000000, int(share_read),
                                            None, 3, 0x80, None)
                if handle == wt.HANDLE(-1).value:
                    raise ctypes.WinError(ctypes.get_last_error())
                return handle

            with self.subTest("identical loaded driver is never rewritten"):
                os.utime(driver, (946684800, 946684800))
                before = driver.stat().st_mtime_ns
                handle = locked()
                try:
                    # This is the original installer failure, reproduced first.
                    with self.assertRaises(PermissionError):
                        with driver.open("wb"):
                            pass
                    elapsed = install()
                    self.assertEqual(driver.stat().st_mtime_ns, before)
                    self.assertEqual(driver.read_bytes(), PAYLOAD)
                    print(f"Locked identical driver: {elapsed:.2f}s, retained without writing")
                finally:
                    kernel.CloseHandle(handle)

            with self.subTest("same size and date do not conceal changed contents"):
                damaged = PAYLOAD[:-1] + b"\x00"
                driver.write_bytes(damaged)
                os.utime(driver, (946684800, 946684800))
                install()
                self.assertEqual(driver.read_bytes(), PAYLOAD)

            with self.subTest("different locked driver aborts before replacing the app"):
                driver.write_bytes(damaged)
                marker.write_bytes(b"old app")
                handle = locked()
                try:
                    install(expected=2)
                    self.assertEqual(driver.read_bytes(), damaged)
                    self.assertEqual(marker.read_bytes(), b"old app")
                finally:
                    kernel.CloseHandle(handle)
                install()
                self.assertEqual(marker.read_bytes(), b"new app")

            with self.subTest("unreadable driver is not silently trusted"):
                marker.write_bytes(b"old app")
                handle = locked(share_read=False)
                try:
                    install(expected=2)
                    self.assertEqual(marker.read_bytes(), b"old app")
                finally:
                    kernel.CloseHandle(handle)
                self.assertEqual(driver.read_bytes(), PAYLOAD)

            with self.subTest("uninstall then reinstall with the driver still loaded"):
                handle = locked()
                try:
                    uninstall()
                    before = driver.stat().st_mtime_ns
                    install()
                    self.assertEqual(driver.stat().st_mtime_ns, before)
                finally:
                    kernel.CloseHandle(handle)

            with self.subTest("update uninstall preserves the reusable driver"):
                uninstall(update=True)
                self.assertEqual(driver.read_bytes(), PAYLOAD)
                install()

            with self.subTest("ordinary uninstall removes an unlocked driver"):
                uninstall()
                self.assertFalse(driver.exists())

    @unittest.skipUnless(WINDOWS, "Windows executable fixture required")
    def test_guard_failure_retains_application_and_update_never_uninstalls_guard(self):
        with tempfile.TemporaryDirectory(prefix="st-guard-install-") as tmp:
            directory = Path(tmp) / "App with spaces"
            marker = directory / "app-marker.txt"
            log = Path(tmp) / "guard.log"
            environment = dict(os.environ, ST_FIXTURE_GUARD_LOG=str(log))

            def invoke(uninstall=False, update=False, fail=False):
                env = dict(environment, ST_FIXTURE_GUARD_RESULT="2" if fail else "0")
                args = [str(directory / "uninstall.exe" if uninstall else self.installer), "/S"]
                if update: args.append("/UPDATE")
                command = subprocess.list2cmdline(args)
                command += f" _?={directory}" if uninstall else f" /D={directory}"
                result = subprocess.run(command, env=env, timeout=30)
                self.assertEqual(result.returncode, 2 if fail else 0)
                return log.read_text().splitlines()[-1]

            directory.mkdir()
            marker.write_bytes(b"old app")
            self.assertEqual(invoke(fail=True), "check-update")
            self.assertEqual(marker.read_bytes(), b"old app")
            self.assertEqual(invoke(), "check-update")
            self.assertEqual(marker.read_bytes(), b"new app")
            self.assertEqual(invoke(uninstall=True, update=True, fail=True), "check-update")
            self.assertTrue(marker.exists())
            self.assertEqual(invoke(uninstall=True, fail=True), "uninstall")
            self.assertTrue(marker.exists())
            self.assertEqual(invoke(uninstall=True, update=True), "check-update")
            self.assertFalse(marker.exists())
            invoke()
            self.assertEqual(invoke(uninstall=True), "uninstall")
            self.assertFalse(marker.exists())


class InstallerConfigurationTests(unittest.TestCase):
    def test_driver_is_not_also_overwritten_by_tauri_resource_extraction(self):
        config = json.loads((ROOT / "src-tauri/tauri.release.conf.json").read_text())
        bundle = config["bundle"]
        self.assertEqual(bundle["windows"]["nsis"]["installerHooks"], "windows/installer-hooks.nsh")
        self.assertNotIn("resources/proxybridge/", bundle["resources"])
        self.assertNotIn("tools/proxybridge/WinDivert64.sys", bundle["resources"].values())
        expected = {"ProxyBridge_CLI.exe", "ProxyBridgeCore.dll", "WinDivert.dll",
                    "LICENSE.ProxyBridge.txt", "LICENSE.WinDivert.txt", "source-revision.txt"}
        actual = {Path(path).name for path in bundle["resources"].values()
                  if path.startswith("tools/proxybridge/")}
        self.assertEqual(actual, expected)


if __name__ == "__main__":
    unittest.main(verbosity=2)
