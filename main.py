"""Entry point for Remote GPU Monitor for Windows."""

from __future__ import annotations

import sys

from gpu_monitor.app import main

if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
