"""Formatting helpers for GPU readings, relative timestamps, and clipboard snapshots."""

from __future__ import annotations

import datetime
import time

from .i18n import tr
from .monitor import MonitorState
from .parser import GpuProcess, project_path

STATE_KEYS = {
    "CONNECTING": "connecting",
    "CONNECTED": "connected",
    "REFRESHING": "refreshing",
    "STALE": "stale",
    "ERROR": "error",
    "PAUSED": "paused",
}


def gib(mib: float) -> str:
    return f"{mib / 1024.0:.1f} GiB"


def gib_value(mib: float) -> str:
    return f"{mib / 1024.0:.1f}"


def shown(value: float | None, suffix: str = "") -> str:
    if value is None:
        return "—"
    if isinstance(value, float) and value.is_integer():
        return f"{int(value)}{suffix}"
    return f"{value:.1f}{suffix}" if isinstance(value, float) else f"{value}{suffix}"


def state_text(language: str, state: str) -> str:
    return tr(language, STATE_KEYS.get(state, state))


def route_text(language: str, route: str) -> str:
    return tr(language, "fallbackRoute" if route == "fallback" else "primaryRoute")


def process_summary(proc: GpuProcess, language: str) -> str:
    parts = [
        proc.user or tr(language, "unknownUser"),
        f"PID {proc.pid}",
        gib(proc.used_mib) if proc.used_mib is not None else None,
        proc.elapsed,
    ]
    return " · ".join(p for p in parts if p)


def format_updated(status: MonitorState, language: str, now_ms: float | None = None) -> str:
    snapshot = status.snapshot
    if snapshot is None:
        return ""
    if now_ms is None:
        now_ms = time.time() * 1000.0
    age = max(0, int((now_ms - snapshot.last_success_at) // 1000))
    if age < 60:
        relative = tr(language, "secondsAgo", count=age)
    else:
        relative = tr(language, "minutesAgo", count=age // 60)
    dt = datetime.datetime.fromtimestamp(snapshot.last_success_at / 1000.0)
    time_str = dt.strftime("%H:%M:%S")
    return tr(language, "updated", time=time_str, age=relative, route=route_text(language, snapshot.route))


def format_copy_text(status: MonitorState, language: str) -> str:
    snapshot = status.snapshot
    last_sample = (
        datetime.datetime.fromtimestamp(snapshot.last_success_at / 1000.0).strftime("%Y-%m-%d %H:%M:%S")
        if snapshot
        else "—"
    )
    lines = [
        "Remote GPU Monitor",
        f"{tr(language, 'server')}: {status.config.display_name}",
        f"{tr(language, 'status')}: {state_text(language, status.state)}",
        f"{tr(language, 'route')}: {route_text(language, snapshot.route) if snapshot else '—'}",
        f"{tr(language, 'lastSample')}: {last_sample}",
        f"{tr(language, 'isStale')}: {tr(language, 'yes' if status.stale else 'no')}",
        f"{tr(language, 'refreshInterval')}: {tr(language, 'secondsOption', seconds=status.interval)}",
    ]
    if snapshot:
        for gpu in snapshot.gpus:
            lines.extend(
                [
                    "",
                    f"GPU {gpu.index}",
                    f"UUID: {gpu.uuid}",
                    f"Name: {gpu.name}",
                    f"{tr(language, 'utilization')}: {shown(gpu.utilization_percent, '%')}",
                    f"{tr(language, 'vram')}: {gib(gpu.used_mib)} / {gib(gpu.total_mib)}",
                    f"{tr(language, 'free')} {tr(language, 'vram')}: {gib(gpu.free_mib)}",
                    f"{tr(language, 'temperature')}: {shown(gpu.temperature_c, '°C')}",
                    f"{tr(language, 'power')}: {shown(gpu.power_w, 'W')}",
                ]
            )
            for proc in gpu.processes:
                lines.append(f"  {process_summary(proc, language)}")
                proj = project_path(proc)
                if proj:
                    lines.append(f"    {proj}")
                if proc.command:
                    lines.append(f"    {proc.command}")
    return "\n".join(lines)


def format_tray_tooltip(status: MonitorState, language: str) -> str:
    name = status.config.display_name
    snap = status.snapshot
    if snap and snap.gpus:
        if len(snap.gpus) == 1:
            g = snap.gpus[0]
            util = shown(g.utilization_percent, "%")
            tip = f"{name} · {util} · {gib_value(g.used_mib)}/{gib_value(g.total_mib)} GiB"
        else:
            utils = [g.utilization_percent for g in snap.gpus if g.utilization_percent is not None]
            avg = f"{sum(utils) / len(utils):.0f}%" if utils else "—"
            tip = f"{name} · {tr(language, 'gpuCount', count=len(snap.gpus))} · avg {avg}"
        if status.stale or status.paused:
            tip += f" ({state_text(language, status.state)})"
    else:
        tip = f"{name} · {state_text(language, status.state)}"
    return tip[:127]
