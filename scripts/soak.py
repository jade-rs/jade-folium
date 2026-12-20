"""Repeat the scan round trip and sample RSS on macOS. See docs/soak.md."""
import argparse
import csv
import os
from pathlib import Path
import subprocess
import tempfile
import time


def sample(worker, samples):
    writer = csv.writer(samples)
    writer.writerow(["epoch_s", "pid", "ppid", "rss_kib", "command"])
    while worker.poll() is None:
        rows = subprocess.check_output(
            ["ps", "-axo", "pid=,ppid=,rss=,comm="], text=True, errors="replace"
        )
        now = f"{time.time():.3f}"
        for line in rows.splitlines():
            fields = line.split(None, 3)
            if len(fields) == 4 and str(worker.pid) in fields[:2]:
                writer.writerow([now, *fields[:3], Path(fields[3]).name])
        samples.flush()
        time.sleep(0.5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for logs")
    parser.add_argument("--seconds", type=int, default=1800)
    args = parser.parse_args()
    if args.seconds < 1:
        parser.error("--seconds must be positive")
    output = args.output.resolve()
    output.mkdir()
    os.chdir(Path(__file__).resolve().parents[1])
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "folium",
                    "--example", "soak"], check=True)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        pdf = folder / "scan.pdf"
        subprocess.run(["swiftc", "-O", "scripts/scan-memory.swift",
                        "-o", folder / "create"], check=True)
        subprocess.run([folder / "create", pdf], check=True)
        print("bytes per PDF", pdf.stat().st_size, flush=True)
        with (output / "iterations.log").open("x") as log, \
                (output / "samples.csv").open("x", newline="") as samples:
            cmd = ["target/release/examples/soak", pdf, str(args.seconds), output / "stop"]
            with subprocess.Popen(cmd, stdout=log) as worker:
                print("pid", worker.pid, flush=True)
                try:
                    sample(worker, samples)
                finally:
                    if worker.poll() is None:
                        (output / "stop").touch()
            if worker.returncode:
                raise SystemExit(worker.returncode)


if __name__ == "__main__":
    main()
