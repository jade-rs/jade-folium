"""Measure peak RSS of real PDF inspection batches on macOS."""
from pathlib import Path
import os
import shutil
import statistics
import subprocess
import tempfile

os.chdir(Path(__file__).resolve().parents[1])
subprocess.run(["cargo", "build", "--locked", "--release", "-p", "folium",
                "--example", "memory"], check=True)
binary = Path("target/release/examples/memory")
runs = {10: [], 100: []}
with tempfile.TemporaryDirectory() as tmp:
    files = [Path(tmp) / f"{i}.pdf" for i in range(max(runs))]
    subprocess.run(["swift", "examples/sample.swift", files[0]], check=True)
    for path in files[1:]:
        shutil.copyfile(files[0], path)
    print("PDF bytes:", files[0].stat().st_size)
    print("files parent_bytes helper_bytes")
    for _ in range(5):
        for count, samples in runs.items():
            result = subprocess.check_output([binary, *files[:count]], text=True)
            completed, parent, helper = map(int, result.split())
            if completed != count or min(parent, helper) <= 0:
                raise RuntimeError(result)
            print(result.strip(), flush=True)
            samples.append((parent, helper))

for count, samples in runs.items():
    for name, values in zip(("parent", "helper"), zip(*samples)):
        mib = [value / 2**20 for value in values]
        print(f"{count} {name} median {statistics.median(mib):.2f} MiB "
              f"range {min(mib):.2f}–{max(mib):.2f}")
