"""Strict CSV and process output parser for nvidia-smi queries."""

from __future__ import annotations

import dataclasses
import math
import re

PROCESS_MARKER = "##processes"
GPU_COLUMNS = 9
_UNKNOWN_RE = re.compile(r"^(?:N/A|\[N/A\]|\[Not Supported\]|Not Supported)$", re.IGNORECASE)
_NUMBER_RE = re.compile(r"^(?:\d+(?:\.\d*)?|\.\d+)$")
_DIGITS_RE = re.compile(r"^\d+$")
_PROCESS_MEM_RE = re.compile(r"^\d+(?:\.\d+)?$")
_SCRIPT_RE = re.compile(r"\.(?:py|sh)$")
_MARKER_RE = re.compile(rf"^{re.escape(PROCESS_MARKER)}\r?$", re.MULTILINE)


class GpuDataError(Exception):
    def __init__(self, message: str, code: str = "INVALID_GPU_DATA") -> None:
        super().__init__(message)
        self.code = code


@dataclasses.dataclass(frozen=True)
class GpuProcess:
    gpu_uuid: str
    pid: int
    used_mib: float | None
    user: str | None
    elapsed: str | None
    cwd: str | None
    command: str


@dataclasses.dataclass(frozen=True)
class GpuInfo:
    index: int
    uuid: str
    name: str
    used_mib: float
    free_mib: float
    total_mib: float
    utilization_percent: float | None
    temperature_c: float | None
    power_w: float | None
    processes: tuple[GpuProcess, ...] = ()


def parse_csv(text: str) -> list[list[str]]:
    """Parse RFC-style CSV matching the original extension's strict rules."""
    rows: list[list[str]] = []
    row: list[str] = []
    field: list[str] = []
    quoted = False
    after_quote = False
    n = len(text)
    i = 0

    def end_record(ch: str, idx: int) -> int:
        nonlocal row, field
        row.append("".join(field))
        rows.append(row)
        row = []
        field = []
        if ch == "\r" and idx + 1 < n and text[idx + 1] == "\n":
            return idx + 1
        return idx

    while i < n:
        c = text[i]
        if quoted:
            if c != '"':
                field.append(c)
            elif i + 1 < n and text[i + 1] == '"':
                field.append('"')
                i += 1
            else:
                quoted = False
                after_quote = True
        elif after_quote:
            if c == ",":
                row.append("".join(field))
                field = []
                after_quote = False
            elif c in ("\n", "\r"):
                i = end_record(c, i)
                after_quote = False
            elif c not in (" ", "\t"):
                raise GpuDataError("Malformed quoted CSV", "CSV_PARSE_FAILED")
        elif c == '"' and "".join(field).strip() == "":
            field = []
            quoted = True
        elif c == ",":
            row.append("".join(field))
            field = []
        elif c in ("\n", "\r"):
            i = end_record(c, i)
        elif c == '"':
            raise GpuDataError("Unexpected CSV quote", "CSV_PARSE_FAILED")
        else:
            field.append(c)
        i += 1

    if quoted:
        raise GpuDataError("Unclosed CSV quote", "CSV_PARSE_FAILED")
    if after_quote or row or field:
        row.append("".join(field))
        rows.append(row)

    return [r for r in rows if not (len(r) == 1 and r[0].strip() == "")]


def _parse_number(value: str, name: str, optional: bool = False) -> float | None:
    s = value.strip()
    if optional and _UNKNOWN_RE.match(s):
        return None
    if not s or not _NUMBER_RE.match(s):
        raise GpuDataError(f"Invalid {name}: {s}")
    num = float(s)
    if not math.isfinite(num):
        raise GpuDataError(f"Invalid {name}: {s}")
    return num


def parse_gpu_snapshot(csv_text: str) -> list[GpuInfo]:
    rows = parse_csv(csv_text)
    if not rows:
        raise GpuDataError("Empty GPU output", "CSV_PARSE_FAILED")

    seen_indices: set[int] = set()
    seen_uuids: set[str] = set()
    gpus: list[GpuInfo] = []

    for row in rows:
        if len(row) != GPU_COLUMNS:
            raise GpuDataError(f"Expected {GPU_COLUMNS} columns, got {len(row)}", "CSV_PARSE_FAILED")

        idx_num = _parse_number(row[0], "GPU index")
        assert idx_num is not None
        if not idx_num.is_integer():
            raise GpuDataError("Invalid GPU index")
        index = int(idx_num)

        uuid = row[1].strip()
        name = row[2].strip()
        if not uuid or not name or index in seen_indices or uuid in seen_uuids:
            raise GpuDataError("Missing or duplicate GPU identity")
        seen_indices.add(index)
        seen_uuids.add(uuid)

        used_mib = _parse_number(row[3], "used memory")
        free_mib = _parse_number(row[4], "free memory")
        total_mib = _parse_number(row[5], "total memory")
        util = _parse_number(row[6], "utilization", optional=True)
        temp = _parse_number(row[7], "temperature", optional=True)
        power = _parse_number(row[8], "power", optional=True)
        assert used_mib is not None and free_mib is not None and total_mib is not None

        if total_mib <= 0 or used_mib > total_mib or free_mib > total_mib or (util is not None and util > 100):
            raise GpuDataError("GPU measurement out of range")

        gpus.append(
            GpuInfo(
                index=index,
                uuid=uuid,
                name=name,
                used_mib=used_mib,
                free_mib=free_mib,
                total_mib=total_mib,
                utilization_percent=util,
                temperature_c=temp,
                power_w=power,
            )
        )

    gpus.sort(key=lambda g: g.index)
    return gpus


def parse_processes(text: str) -> list[GpuProcess]:
    """Parse best-effort TSV process section; malformed lines are skipped."""
    processes: list[GpuProcess] = []
    for line in re.split(r"\r?\n", text):
        fields = line.split("\t")
        if len(fields) < 7 or not _DIGITS_RE.match(fields[1].strip()):
            continue
        gpu_uuid, pid_s, mem_s, user_s, elapsed_s, cwd_s = (f.strip() for f in fields[:6])
        command = " ".join(fields[6:]).strip()
        used_mib = float(mem_s) if _PROCESS_MEM_RE.match(mem_s) else None
        processes.append(
            GpuProcess(
                gpu_uuid=gpu_uuid,
                pid=int(pid_s),
                used_mib=used_mib,
                user=user_s or None,
                elapsed=elapsed_s or None,
                cwd=cwd_s or None,
                command=command,
            )
        )
    return processes


def parse_remote_output(output: str) -> list[GpuInfo]:
    match = _MARKER_RE.search(output)
    if not match:
        return parse_gpu_snapshot(output)

    gpus = parse_gpu_snapshot(output[: match.start()])
    processes = parse_processes(output[match.end() :])
    by_uuid: dict[str, list[GpuProcess]] = {}
    for proc in processes:
        by_uuid.setdefault(proc.gpu_uuid, []).append(proc)

    return [
        GpuInfo(
            index=g.index,
            uuid=g.uuid,
            name=g.name,
            used_mib=g.used_mib,
            free_mib=g.free_mib,
            total_mib=g.total_mib,
            utilization_percent=g.utilization_percent,
            temperature_c=g.temperature_c,
            power_w=g.power_w,
            processes=tuple(by_uuid.get(g.uuid, ())),
        )
        for g in gpus
    ]


def project_path(process: GpuProcess) -> str | None:
    """Working directory when readable, otherwise script path on command line."""
    script: str | None = None
    tokens = process.command.split()
    for token in tokens[1:]:
        if _SCRIPT_RE.search(token):
            script = token
            break

    path = process.cwd if process.cwd is not None else script
    if not path or not process.user:
        return path

    home = f"/home/{process.user}"
    if path == home or path.startswith(f"{home}/"):
        return "~" + path[len(home) :]
    return path
