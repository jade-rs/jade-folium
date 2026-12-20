"""Summarize a complete Apple GPU sample log in five-minute windows of one soak."""
import argparse
import csv
import statistics
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("soak", type=Path, help="directory produced by scripts/soak.py")
parser.add_argument("gpu", type=Path, help="CSV produced by scripts/gpu-memory.py")
args = parser.parse_args()

with (args.soak / "samples.csv").open() as stream:
    start = float(next(csv.DictReader(stream))["epoch_s"])
with (args.soak / "iterations.log").open() as stream:
    next(stream)
    elapsed = float(list(csv.reader(stream))[-1][1])
with args.gpu.open() as stream:
    rows = [(int(row["unix"]) - start, int(row["allocated"]) / 2**20,
             int(row["in_use"]) / 2**20) for row in csv.DictReader(stream)]
if rows[0][0] > 0 or rows[-1][0] < elapsed:
    raise SystemExit("Capture GPU samples before starting the soak and through its end.")

print("seconds,samples,allocated_median_mib,allocated_max_mib,in_use_median_mib,in_use_max_mib")
for t in range(0, int(elapsed), 300):
    window = [row for row in rows if t <= row[0] < min(t + 300, elapsed)]
    if not window:
        raise SystemExit(f"No GPU samples in window starting at {t} seconds.")
    metrics = [f"{fn(column):.2f}" for column in list(zip(*window))[1:]
               for fn in (statistics.median, max)]
    print(t, len(window), *metrics, sep=",")
