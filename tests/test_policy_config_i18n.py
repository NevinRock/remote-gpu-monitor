"""Unit tests for policy, config persistence, formatting, and localization."""

import tempfile
import unittest
from pathlib import Path

from gpu_monitor.config import AppConfig, ConfigStore
from gpu_monitor.formatters import format_copy_text, format_tray_tooltip
from gpu_monitor.i18n import APPEARANCES, LANGUAGES, tr
from gpu_monitor.monitor import MonitorState, Snapshot
from gpu_monitor.parser import GpuInfo
from gpu_monitor.policy import interval_for, is_stale, memory_level


class PolicyConfigI18nTests(unittest.TestCase):
    def test_memory_levels(self) -> None:
        self.assertEqual(memory_level(79.9), "normal")
        self.assertEqual(memory_level(80.0), "warning")
        self.assertEqual(memory_level(89.9), "warning")
        self.assertEqual(memory_level(90.0), "critical")

    def test_intervals_and_staleness(self) -> None:
        cfg = AppConfig(refresh_interval=60, battery_interval=300, power_aware=True)
        self.assertEqual(interval_for(cfg, False), 60)
        self.assertEqual(interval_for(cfg, True), 300)
        self.assertEqual(interval_for(cfg, None), 60)
        fixed = AppConfig(refresh_interval=60, battery_interval=300, power_aware=False)
        self.assertEqual(interval_for(fixed, True), 60)

        invalid = AppConfig(refresh_interval=7, battery_interval=999).normalized()
        self.assertEqual(invalid.refresh_interval, 60)
        self.assertEqual(invalid.battery_interval, 300)

        self.assertTrue(is_stale(0, False, 60, now_ms=200_000))
        self.assertTrue(is_stale(199_000, True, 60, now_ms=200_000))
        self.assertFalse(is_stale(199_000, False, 60, now_ms=200_000))
        self.assertFalse(is_stale(None, True, 60, now_ms=200_000))

    def test_config_store_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "nested" / "config.json"
            store = ConfigStore(path)
            default = store.load()
            self.assertEqual(default.primary_host, "")
            self.assertEqual(default.refresh_interval, 60)
            self.assertTrue(default.power_aware)
            self.assertEqual(default.ui_language, "zh")
            self.assertEqual(default.appearance, "dark")

            saved = store.save(
                AppConfig(
                    display_name="Lab Server",
                    primary_host="gpu-box",
                    fallback_host="gpu-jump",
                    refresh_interval=30,
                    ui_language="en",
                    appearance="light",
                )
            )
            loaded = store.load()
            self.assertEqual(saved, loaded)
            self.assertEqual(loaded.primary_host, "gpu-box")
            self.assertEqual(loaded.ui_language, "en")
            self.assertEqual(loaded.appearance, "light")

    def test_i18n_and_formatters(self) -> None:
        self.assertEqual(LANGUAGES, ("zh", "en"))
        self.assertEqual(APPEARANCES, ("dark", "light"))
        self.assertEqual(tr("zh", "theme"), "面板主题")
        self.assertEqual(tr("en", "theme"), "Panel theme")
        self.assertEqual(tr("en", "gpuCount", count=8), "8 GPUs")
        self.assertEqual(tr("zh", "gpuCount", count=8), "8 张 GPU")

        gpu = GpuInfo(
            index=0,
            uuid="GPU-1234",
            name="RTX 4090",
            used_mib=12288,
            free_mib=12288,
            total_mib=24576,
            utilization_percent=65,
            temperature_c=58,
            power_w=280,
        )
        snap = Snapshot(gpus=(gpu,), route="primary", server_id="lab", last_success_at=1_700_000_000_000.0)
        st = MonitorState(
            state="CONNECTED",
            snapshot=snap,
            error=None,
            failed=False,
            paused=False,
            interval=60,
            stale=False,
            on_battery=False,
            config=AppConfig(display_name="Lab", primary_host="lab"),
            last_attempt_at=1_700_000_000_000.0,
        )
        copied = format_copy_text(st, "en")
        self.assertIn("UUID: GPU-1234", copied)
        self.assertIn("RTX 4090", copied)
        tip = format_tray_tooltip(st, "zh")
        self.assertLessEqual(len(tip), 127)
        self.assertIn("65%", tip)


if __name__ == "__main__":
    unittest.main()
