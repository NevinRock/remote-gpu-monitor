"""Unit tests for the Monitor polling state machine."""

import threading
import time
import unittest
from typing import Callable

from gpu_monitor.collector import CollectionError
from gpu_monitor.config import AppConfig
from gpu_monitor.monitor import Monitor
from gpu_monitor.parser import GpuInfo

SAMPLE_GPU = [
    GpuInfo(
        index=0,
        uuid="GPU-0",
        name="A800",
        used_mib=100,
        free_mib=900,
        total_mib=1000,
        utilization_percent=50,
        temperature_c=40,
        power_w=100,
    )
]


class FakeCollector:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.calls: list[str] = []
        self.responses: list[Callable[[], list[GpuInfo]]] = []
        self.cancelled = 0

    def collect(self, _config: AppConfig, host: str, timeout_seconds: float = 15.0) -> list[GpuInfo]:
        with self.lock:
            self.calls.append(host)
            fn = self.responses.pop(0)
        return fn()

    def cancel(self) -> None:
        with self.lock:
            self.cancelled += 1


def _wait_until(predicate: Callable[[], bool], timeout: float = 3.0) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(0.01)
    return False


class MonitorTests(unittest.TestCase):
    def test_missing_host_sets_error(self) -> None:
        m = Monitor(AppConfig(primary_host=""), lambda: None, FakeCollector(), lambda: False)
        m.start()
        self.assertEqual(m.status().state, "ERROR")
        m.stop()

    def test_initial_poll_fallback_stale_pause_resume_and_reconfigure(self) -> None:
        cfg = AppConfig(
            display_name="Test",
            primary_host="first",
            fallback_host="second",
            refresh_interval=60,
            battery_interval=300,
            power_aware=True,
        )
        fake = FakeCollector()
        fake.responses.append(lambda: list(SAMPLE_GPU))
        m = Monitor(cfg, lambda: None, fake, lambda: True)
        m.start()
        self.assertTrue(_wait_until(lambda: m.status().state == "CONNECTED"))
        self.assertEqual(fake.calls, ["first"])
        self.assertEqual(m.status().interval, 300)

        # Primary fails -> fallback succeeds
        def offline() -> list[GpuInfo]:
            raise CollectionError("CONNECTION_FAILED", "offline")

        fake.responses.extend([offline, lambda: list(SAMPLE_GPU)])
        m.refresh()
        self.assertTrue(_wait_until(lambda: len(fake.calls) == 3 and m.status().state == "CONNECTED"))
        self.assertEqual(fake.calls, ["first", "first", "second"])
        self.assertEqual(m.status().snapshot.route, "fallback")  # type: ignore[union-attr]
        self.assertFalse(m.status().stale)

        # Both fail -> last-good snapshot marked stale
        fake.responses.extend([offline, offline])
        m.refresh()
        self.assertTrue(_wait_until(lambda: m.status().state == "STALE"))
        self.assertTrue(m.status().stale)
        self.assertEqual(m.status().snapshot.route, "fallback")  # type: ignore[union-attr]

        # Pause prevents refresh
        m.pause()
        self.assertEqual(m.status().state, "PAUSED")
        call_count = len(fake.calls)
        m.refresh()
        time.sleep(0.05)
        self.assertEqual(len(fake.calls), call_count)

        # Resume triggers refresh
        fake.responses.append(lambda: list(SAMPLE_GPU))
        m.resume()
        self.assertTrue(_wait_until(lambda: m.status().state == "CONNECTED"))
        self.assertEqual(len(fake.calls), call_count + 1)

        # Reconfigure while in-flight discards obsolete result and queries new server
        release = threading.Event()
        started = threading.Event()

        def slow() -> list[GpuInfo]:
            started.set()
            release.wait(timeout=3)
            return list(SAMPLE_GPU)

        fake.responses.append(slow)
        m.refresh()
        self.assertTrue(started.wait(timeout=2))

        fake.responses.append(lambda: list(SAMPLE_GPU))
        m.configure(AppConfig(display_name="New", primary_host="new-server", fallback_host=""))
        self.assertIsNone(m.status().snapshot)
        release.set()
        self.assertTrue(_wait_until(lambda: m.status().snapshot is not None and m.status().snapshot.server_id == "new-server"))
        self.assertEqual(fake.calls[-1], "new-server")

        m.stop()
        self.assertGreater(fake.cancelled, 0)


if __name__ == "__main__":
    unittest.main()
