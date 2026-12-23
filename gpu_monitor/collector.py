"""Short-lived SSH collector with strict flags, timeout, and process-tree cleanup."""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import threading
from pathlib import Path
from typing import Callable

from .config import AppConfig
from .parser import GpuInfo, PROCESS_MARKER, parse_remote_output

GPU_FIELDS = (
    "index",
    "uuid",
    "name",
    "memory.used",
    "memory.free",
    "memory.total",
    "utilization.gpu",
    "temperature.gpu",
    "power.draw",
)
GPU_QUERY = f"nvidia-smi --query-gpu={','.join(GPU_FIELDS)} --format=csv,noheader,nounits"

_PROCESS_LOOP = (
    'case "$pid" in ""|*[!0-9]*) continue;; esac',
    "user=$(stat -c %U /proc/$pid 2>/dev/null)",
    "etime=$(ps -o etime= -p $pid 2>/dev/null)",
    "cwd=$(readlink /proc/$pid/cwd 2>/dev/null)",
    'args=$(tr "\\0\\t\\n" "   " < /proc/$pid/cmdline 2>/dev/null | head -c 400)',
    'printf "%s\\t%s\\t%s\\t%s\\t%s\\t%s\\t%s\\n" "$uuid" "$pid" "$mem" "$user" "$etime" "$cwd" "$args"',
)
_PROCESS_SCRIPT = "; ".join(
    (
        f'echo "{PROCESS_MARKER}"',
        "nvidia-smi --query-compute-apps=gpu_uuid,pid,used_memory --format=csv,noheader,nounits 2>/dev/null"
        f' | while IFS=", " read -r uuid pid mem rest; do {"; ".join(_PROCESS_LOOP)}; done',
        "true",
    )
)
REMOTE_COMMAND = f"sh -c 'export LC_ALL=C; {GPU_QUERY} || exit; {_PROCESS_SCRIPT}'"

MAX_OUTPUT_LENGTH = 262_144

_CREATE_NO_WINDOW = 0x08000000 if sys.platform == "win32" else 0
_CREATE_NEW_PROCESS_GROUP = 0x00000200 if sys.platform == "win32" else 0

_UNSAFE_HOST_RE = re.compile(r"^-|[\r\n\0]")
_HOST_KEY_RE = re.compile(
    r"host key verification failed|remote host identification has changed|no .* host key is known"
)
_AUTH_RE = re.compile(r"permission denied|authentication failed")
_NVIDIA_MISSING_RE = re.compile(r"nvidia-smi: (?:command )?not found")
_CONN_RE = re.compile(r"could not resolve|connection refused|network is unreachable|timed out")


class CollectionError(Exception):
    def __init__(self, code: str, message: str) -> None:
        super().__init__(message)
        self.code = code


def _find_ssh(configured: str) -> str:
    candidate = configured.strip()
    if candidate:
        path = Path(candidate)
        if not path.is_file():
            raise CollectionError("SSH_NOT_FOUND", "SSH executable not found")
        return str(path)

    found = shutil.which("ssh")
    if found:
        return found

    if sys.platform == "win32":
        system_root = os.environ.get("SystemRoot", r"C:\Windows")
        fallback = Path(system_root) / "System32" / "OpenSSH" / "ssh.exe"
        if fallback.is_file():
            return str(fallback)

    raise CollectionError("SSH_NOT_FOUND", "SSH executable not found")


def ssh_argv(config: AppConfig, host: str) -> list[str]:
    ssh = _find_ssh(config.ssh_executable)
    if not host or _UNSAFE_HOST_RE.search(host):
        raise CollectionError("CONFIGURATION_ERROR", "Invalid SSH host alias")

    config_path = config.ssh_config_path.strip()
    if config_path and not Path(config_path).is_file():
        raise CollectionError("CONFIGURATION_ERROR", "SSH config path must name a regular file")

    argv = [
        ssh,
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "NumberOfPasswordPrompts=0",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "ConnectionAttempts=1",
        "-o",
        "RequestTTY=no",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
        "-o",
        "ControlPersist=no",
    ]
    if config_path:
        argv.extend(["-F", config_path])
    argv.extend(["--", host, REMOTE_COMMAND])
    return argv


def classify_failure(stderr: str, status: int) -> CollectionError:
    s = (stderr or "").lower()
    if _HOST_KEY_RE.search(s):
        return CollectionError("HOST_KEY_ERROR", "Verify the host key in a terminal first")
    if _AUTH_RE.search(s):
        return CollectionError("AUTHENTICATION_FAILED", "SSH authentication failed")
    if _NVIDIA_MISSING_RE.search(s):
        return CollectionError("NVIDIA_SMI_NOT_FOUND", "Remote nvidia-smi not found")
    if _CONN_RE.search(s):
        return CollectionError("CONNECTION_FAILED", "SSH connection failed")
    return CollectionError(
        "REMOTE_COMMAND_FAILED",
        f"Remote command failed (exit {status}): {stderr[:400]}",
    )


def terminate_process_tree(proc: subprocess.Popen[bytes]) -> None:
    """Kill the SSH process and any ProxyJump child processes it spawned."""
    pid = proc.pid
    if sys.platform == "win32":
        try:
            subprocess.run(
                ["taskkill", "/PID", str(pid), "/T", "/F"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                creationflags=_CREATE_NO_WINDOW,
                timeout=5,
                check=False,
            )
            return
        except (OSError, subprocess.SubprocessError):
            pass
    try:
        proc.kill()
    except OSError:
        pass


class Collector:
    """Executes one cancellable, timeout-bounded SSH GPU query at a time."""

    def __init__(
        self,
        argv_builder: Callable[[AppConfig, str], list[str]] = ssh_argv,
    ) -> None:
        self._argv_builder = argv_builder
        self._lock = threading.Lock()
        self._process: subprocess.Popen[bytes] | None = None
        self._cancel_event: threading.Event | None = None

    def cancel(self) -> None:
        with self._lock:
            proc = self._process
            event = self._cancel_event
            if event is not None:
                event.set()
        if proc is not None and proc.poll() is None:
            terminate_process_tree(proc)

    def collect(self, config: AppConfig, host: str, timeout_seconds: float = 15.0) -> list[GpuInfo]:
        argv = self._argv_builder(config, host)
        cancel_event = threading.Event()
        creationflags = _CREATE_NO_WINDOW | _CREATE_NEW_PROCESS_GROUP

        try:
            proc = subprocess.Popen(
                argv,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                creationflags=creationflags,
                shell=False,
            )
        except FileNotFoundError as exc:
            raise CollectionError("SSH_NOT_FOUND", f"SSH executable not found: {exc}") from exc
        except OSError as exc:
            raise CollectionError("CONFIGURATION_ERROR", f"Failed to launch SSH: {exc}") from exc

        with self._lock:
            self._process = proc
            self._cancel_event = cancel_event

        timed_out = False
        try:
            try:
                stdout_b, stderr_b = proc.communicate(timeout=timeout_seconds)
            except subprocess.TimeoutExpired:
                timed_out = True
                terminate_process_tree(proc)
                try:
                    proc.communicate(timeout=3)
                except (subprocess.TimeoutExpired, OSError):
                    try:
                        proc.kill()
                    except OSError:
                        pass
                raise CollectionError("TIMEOUT", f"SSH query exceeded {int(timeout_seconds)} seconds")

            if cancel_event.is_set():
                raise CollectionError("CANCELLED", "SSH query cancelled")

            stdout = (stdout_b or b"").decode("utf-8", errors="replace")
            stderr = (stderr_b or b"").decode("utf-8", errors="replace")

            if proc.returncode != 0:
                raise classify_failure(stderr, proc.returncode)
            if len(stdout) > MAX_OUTPUT_LENGTH:
                raise CollectionError("INVALID_GPU_DATA", "GPU output too large")
            return parse_remote_output(stdout)
        finally:
            with self._lock:
                if self._process is proc:
                    self._process = None
                    self._cancel_event = None
