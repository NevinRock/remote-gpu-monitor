"""Non-overlapping polling state machine with fallback route and battery awareness."""

from __future__ import annotations

import dataclasses
import threading
import time
from typing import Callable

from .collector import Collector
from .config import AppConfig
from .parser import GpuInfo
from .policy import interval_for, is_stale
from .power import read_on_battery

POWER_CHECK_INTERVAL_SEC = 15.0


@dataclasses.dataclass(frozen=True)
class Snapshot:
    gpus: tuple[GpuInfo, ...]
    route: str  # 'primary' or 'fallback'
    server_id: str
    last_success_at: float  # epoch milliseconds


@dataclasses.dataclass(frozen=True)
class MonitorError:
    code: str
    message: str


@dataclasses.dataclass(frozen=True)
class MonitorState:
    state: str
    snapshot: Snapshot | None
    error: MonitorError | None
    failed: bool
    paused: bool
    interval: int
    stale: bool
    on_battery: bool | None
    config: AppConfig
    last_attempt_at: float


class Monitor:
    """Thread-safe GPU polling controller matching the GNOME extension's semantics."""

    def __init__(
        self,
        config: AppConfig,
        on_change: Callable[[], None],
        collector: Collector | None = None,
        power_reader: Callable[[], bool | None] = read_on_battery,
    ) -> None:
        self._lock = threading.RLock()
        self._config = config.normalized()
        self._on_change = on_change
        self._collector = collector if collector is not None else Collector()
        self._power_reader = power_reader

        self._snapshot: Snapshot | None = None
        self._error: MonitorError | None = None
        self._state: str = "CONNECTING"
        self._failed: bool = False
        self._paused: bool = False
        self._active: bool = False
        self._in_flight: bool = False
        self._pending_refresh: bool = False
        self._generation: int = 0
        self._timer: threading.Timer | None = None
        self._power_timer: threading.Timer | None = None
        self._on_battery: bool | None = None
        self._last_attempt_at: float = 0.0

    def status(self) -> MonitorState:
        with self._lock:
            iv = interval_for(self._config, self._on_battery)
            last_ms = self._snapshot.last_success_at if self._snapshot else None
            return MonitorState(
                state=self._state,
                snapshot=self._snapshot,
                error=self._error,
                failed=self._failed,
                paused=self._paused,
                interval=iv,
                stale=is_stale(last_ms, self._failed, iv),
                on_battery=self._on_battery,
                config=self._config,
                last_attempt_at=self._last_attempt_at,
            )

    def start(self) -> None:
        should_refresh = False
        with self._lock:
            self._active = True
            self._on_battery = self._safe_read_battery()
            self._schedule_power_check()
            if self._config.primary_host:
                should_refresh = True
            else:
                self._state = "ERROR"
                self._error = MonitorError("CONFIGURATION_ERROR", "Set a primary SSH host in Connection Settings")
        if should_refresh:
            self.refresh()
        else:
            self._notify()

    def stop(self) -> None:
        with self._lock:
            self._active = False
            self._generation += 1
            self._clear_timer()
            self._clear_power_timer()
        self._collector.cancel()

    def configure(self, config: AppConfig) -> None:
        normalized = config.normalized()
        should_refresh = False
        cancel_active = False
        with self._lock:
            host_changed = (
                self._config.primary_host != normalized.primary_host
                or self._config.fallback_host != normalized.fallback_host
            )
            self._config = normalized
            self._generation += 1
            cancel_active = True
            self._clear_timer()
            if host_changed:
                self._snapshot = None
            self._error = None
            self._failed = False
            if not self._active:
                return
            if self._paused:
                self._state = "PAUSED"
            elif normalized.primary_host:
                self._state = "CONNECTING"
                if self._in_flight:
                    self._pending_refresh = True
                else:
                    should_refresh = True
            else:
                self._state = "ERROR"
                self._error = MonitorError("CONFIGURATION_ERROR", "Set a primary SSH host in Connection Settings")
        if cancel_active:
            self._collector.cancel()
        self._notify()
        if should_refresh:
            self.refresh()

    def pause(self) -> None:
        with self._lock:
            self._paused = True
            self._generation += 1
            self._clear_timer()
            self._state = "PAUSED"
        self._collector.cancel()
        self._notify()

    def resume(self) -> None:
        should_refresh = False
        with self._lock:
            self._paused = False
            if self._in_flight:
                self._pending_refresh = True
            else:
                should_refresh = True
        if should_refresh:
            self.refresh()

    def refresh(self) -> None:
        with self._lock:
            if not self._active or self._paused or not self._config.primary_host or self._in_flight:
                return
            self._clear_timer()
            self._in_flight = True
            generation = self._generation
            config = self._config
            self._state = "REFRESHING" if self._snapshot is not None else "CONNECTING"
            self._last_attempt_at = time.time() * 1000.0
        self._notify()

        worker = threading.Thread(
            target=self._run_poll,
            args=(generation, config),
            name="gpu-monitor-poll",
            daemon=True,
        )
        worker.start()

    def _run_poll(self, generation: int, config: AppConfig) -> None:
        error: MonitorError | None = None
        new_snapshot: Snapshot | None = None
        routes = (("primary", config.primary_host), ("fallback", config.fallback_host))

        for route, host in routes:
            if not host:
                continue
            try:
                gpus = self._collector.collect(config, host)
                if not self._is_current(generation):
                    break
                new_snapshot = Snapshot(
                    gpus=tuple(gpus),
                    route=route,
                    server_id=host,
                    last_success_at=time.time() * 1000.0,
                )
                error = None
                break
            except Exception as exc:  # noqa: BLE001
                if not self._is_current(generation):
                    break
                code = getattr(exc, "code", "REMOTE_COMMAND_FAILED")
                error = MonitorError(code=code, message=str(exc)[:400])

        rerun = False
        notify_needed = False
        with self._lock:
            if self._is_current(generation):
                if new_snapshot is not None:
                    self._snapshot = new_snapshot
                    self._error = None
                    self._failed = False
                    self._state = "CONNECTED"
                elif error is not None:
                    self._error = error
                    self._failed = True
                    self._state = "STALE" if self._snapshot is not None else "ERROR"
                notify_needed = True
                self._schedule()
            self._in_flight = False
            if self._pending_refresh and self._active and not self._paused:
                self._pending_refresh = False
                rerun = True

        if notify_needed:
            self._notify()
        if rerun:
            self.refresh()

    def _is_current(self, generation: int) -> bool:
        with self._lock:
            return self._active and self._generation == generation and not self._paused

    def _clear_timer(self) -> None:
        if self._timer is not None:
            self._timer.cancel()
            self._timer = None

    def _schedule(self) -> None:
        self._clear_timer()
        if not self._active or self._paused or not self._config.primary_host:
            return
        iv = interval_for(self._config, self._on_battery)
        timer = threading.Timer(float(iv), self.refresh)
        timer.daemon = True
        self._timer = timer
        timer.start()

    def _clear_power_timer(self) -> None:
        if self._power_timer is not None:
            self._power_timer.cancel()
            self._power_timer = None

    def _schedule_power_check(self) -> None:
        self._clear_power_timer()
        if not self._active:
            return
        timer = threading.Timer(POWER_CHECK_INTERVAL_SEC, self._poll_power)
        timer.daemon = True
        self._power_timer = timer
        timer.start()

    def _poll_power(self) -> None:
        changed = False
        with self._lock:
            if not self._active:
                return
            previous = self._on_battery
            self._on_battery = self._safe_read_battery()
            if previous != self._on_battery:
                changed = True
                if not self._in_flight and not self._paused:
                    self._schedule()
            self._schedule_power_check()
        if changed:
            self._notify()

    def _safe_read_battery(self) -> bool | None:
        try:
            return self._power_reader()
        except Exception:  # noqa: BLE001
            return None

    def _notify(self) -> None:
        try:
            self._on_change()
        except Exception:  # noqa: BLE001
            pass
