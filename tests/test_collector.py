"""Unit tests for SSH argv construction, failure classification, timeout, and cancellation."""

import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

from gpu_monitor.collector import CollectionError, Collector, classify_failure, ssh_argv
from gpu_monitor.config import AppConfig


def _pid_alive(pid: int) -> bool:
    if sys.platform != "win32":
        return False
    import ctypes

    SYNCHRONIZE = 0x00100000
    STILL_ACTIVE = 259
    handle = ctypes.windll.kernel32.OpenProcess(SYNCHRONIZE | 0x0400, False, pid)
    if not handle:
        return False
    try:
        code = ctypes.c_ulong()
        if ctypes.windll.kernel32.GetExitCodeProcess(handle, ctypes.byref(code)):
            return code.value == STILL_ACTIVE
        return False
    finally:
        ctypes.windll.kernel32.CloseHandle(handle)


class CollectorTests(unittest.TestCase):
    def test_ssh_argv_and_validation(self) -> None:
        cfg = AppConfig(ssh_executable=sys.executable)
        argv = ssh_argv(cfg, "gpu-host")
        self.assertIn("gpu-host", argv)
        self.assertIn("BatchMode=yes", argv)
        self.assertIn("StrictHostKeyChecking=yes", argv)
        self.assertIn("ControlMaster=no", argv)

        with self.assertRaises(CollectionError) as ctx:
            ssh_argv(AppConfig(ssh_executable=r"C:\definitely\missing\ssh.exe"), "host")
        self.assertEqual(ctx.exception.code, "SSH_NOT_FOUND")

        with self.assertRaises(CollectionError) as ctx:
            ssh_argv(cfg, "-oProxyCommand=evil")
        self.assertEqual(ctx.exception.code, "CONFIGURATION_ERROR")

    def test_classify_failure(self) -> None:
        self.assertEqual(classify_failure("Permission denied (publickey)", 255).code, "AUTHENTICATION_FAILED")
        self.assertEqual(classify_failure("Host key verification failed", 255).code, "HOST_KEY_ERROR")
        self.assertEqual(classify_failure("nvidia-smi: command not found", 127).code, "NVIDIA_SMI_NOT_FOUND")
        self.assertEqual(classify_failure("Connection refused", 255).code, "CONNECTION_FAILED")
        self.assertEqual(classify_failure("boom", 2).code, "REMOTE_COMMAND_FAILED")

    def test_fake_ssh_success(self) -> None:
        script = (
            'print(\'0, GPU-0, "NVIDIA A800", 800, 80000, 81920, 50, 40, 120\')'
        )
        collector = Collector(argv_builder=lambda _c, _h: [sys.executable, "-c", script])
        gpus = collector.collect(AppConfig(), "gpu-host")
        self.assertEqual(len(gpus), 1)
        self.assertEqual(gpus[0].uuid, "GPU-0")

    def test_timeout_and_cancel_kill_child_tree(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            child_pid_file = Path(tmp) / "child.pid"
            child_script = (
                "import subprocess, sys, time\n"
                f"p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'])\n"
                f"open(r'{child_pid_file}', 'w').write(str(p.pid))\n"
                "time.sleep(30)\n"
            )

            # Timeout kills owned tree
            c1 = Collector(argv_builder=lambda _c, _h: [sys.executable, "-c", child_script])
            with self.assertRaises(CollectionError) as ctx:
                c1.collect(AppConfig(), "host", timeout_seconds=1.2)
            self.assertEqual(ctx.exception.code, "TIMEOUT")
            time.sleep(0.3)
            if child_pid_file.exists():
                child_pid = int(child_pid_file.read_text().strip())
                self.assertFalse(_pid_alive(child_pid))
                child_pid_file.unlink()

            # Cancellation kills owned tree
            c2 = Collector(argv_builder=lambda _c, _h: [sys.executable, "-c", child_script])

            def cancel_soon() -> None:
                time.sleep(0.6)
                c2.cancel()

            t = threading.Thread(target=cancel_soon, daemon=True)
            t.start()
            with self.assertRaises(CollectionError) as ctx:
                c2.collect(AppConfig(), "host", timeout_seconds=15.0)
            self.assertEqual(ctx.exception.code, "CANCELLED")
            t.join(timeout=2)
            time.sleep(0.3)
            if child_pid_file.exists():
                child_pid = int(child_pid_file.read_text().strip())
                self.assertFalse(_pid_alive(child_pid))


if __name__ == "__main__":
    unittest.main()
