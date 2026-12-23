"""Polling interval, staleness, and memory threshold policies."""

from __future__ import annotations

import time
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from .config import AppConfig

INTERVALS: tuple[int, ...] = (30, 60, 120, 300)


def memory_level(percent: float) -> str:
    """Return 'normal' (<80%), 'warning' (80%–<90%), or 'critical' (>=90%)."""
    if percent >= 90:
        return "critical"
    if percent >= 80:
        return "warning"
    return "normal"


def interval_for(config: "AppConfig", on_battery: bool | None) -> int:
    """Choose the active polling interval in seconds."""
    base = config.refresh_interval if config.refresh_interval in INTERVALS else 60
    battery = config.battery_interval if config.battery_interval in INTERVALS else 300
    return battery if (config.power_aware and on_battery is True) else base


def is_stale(
    last_success_at: float | None,
    failed: bool,
    interval: int,
    now_ms: float | None = None,
) -> bool:
    """Return whether the current snapshot should be treated as stale."""
    if last_success_at is None:
        return False
    if now_ms is None:
        now_ms = time.time() * 1000.0
    max_age_ms = max(90_000.0, interval * 2500.0)
    return failed or (now_ms - last_success_at > max_age_ms)
