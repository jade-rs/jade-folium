"""Sample resident memory while processing scan fixtures on macOS."""
from collections import defaultdict
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import time


def measure(files):
    peaks = defaultdict(int)
    with subprocess.Popen(["target/release/examples/scan_memory", *files]) as worker:
        while worker.poll() is None:
            rows = subprocess.check_output(
                ["ps", "-ax", "-o", "pid=,ppid=,rss=,comm="], text=True
            )
            for row in rows.splitlines():
                fields = row.split(None, 3)
                if len(fields) < 4:
                    continue
                pid, parent, rss, name = fields
                if str(worker.pid) in (pid, parent):
                    key = Path(name).name.strip("()")
                    peaks[key] = max(peaks[key], int(rss))
            time.sleep(0.2)
    if worker.returncode:
        raise SystemExit(worker.returncode)
    for name, kib in peaks.items():
        print(f"{name} {kib / 1024:.2f} MiB", flush=True)
    for name in ("scan_memory", "ndlocr-lite-rs", "llama-completion", "folium-pdf"):
        if not peaks[name]:
            raise RuntimeError(f"No RSS samples for {name}")


if __name__ == "__main__":
    os.chdir(Path(__file__).resolve().parents[1])
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "folium",
                    "--example", "scan_memory"], check=True)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        files = [folder / f"scan-{i}.pdf" for i in range(2)]
        subprocess.run(["swiftc", "-O", "scripts/scan-memory.swift", "-o", folder / "create"], check=True)
        subprocess.run([folder / "create", files[0]], check=True)
        print("bytes per PDF", files[0].stat().st_size, flush=True)
        shutil.copyfile(*files)
        measure(files)
