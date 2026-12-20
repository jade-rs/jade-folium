"""Summarize a complete Apple GPU sample log in five-minute windows of one soak."""
import argparse
import csv
import statistics
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("soak", type=Path, help="directory produced by scripts/soak.py")
parser.add_argument("gpu", type=Path, help="GPU sample CSV")
parser.add_argument("--boundaries", action="store_true",
                    help="compare ten seconds before start and after each verified document")
args = parser.parse_args()

with (args.soak / "samples.csv").open() as stream:
    start = float(next(csv.DictReader(stream))["epoch_s"])
with (args.soak / "iterations.log").open() as stream:
    next(stream)
    completed = [float(row[1]) for row in csv.reader(stream)]
    if not completed:
        raise SystemExit("No completed documents.")
    elapsed = completed[-1]
with args.gpu.open() as stream:
    rows = [(int(row["unix"]) - start, int(row["allocated"]) / 2**20,
             int(row["in_use"]) / 2**20) for row in csv.DictReader(stream)]
if not rows or rows[0][0] > 0 or rows[-1][0] < elapsed:
    raise SystemExit("Capture GPU samples before starting the soak and through its end.")

def summarize(label, begin, end):
    window = [row for row in rows if begin <= row[0] < end]
    if not window:
        raise SystemExit(f"No GPU samples in window starting at {begin} seconds.")
    metrics = [f"{fn(column):.2f}" for column in list(zip(*window))[1:]
               for fn in (statistics.median, max)]
    print(label, len(window), *metrics, sep=",")


label = "document" if args.boundaries else "seconds"
print(label + ",samples,allocated_median_mib,allocated_max_mib,in_use_median_mib,in_use_max_mib")
if args.boundaries:
    if rows[0][0] > -9 or rows[-1][0] < elapsed + 9:
        raise SystemExit("Capture at least ten seconds on both sides of the run.")
    summarize(0, -10, 0)
    for index, t in enumerate(completed, 1):
        summarize(index, t, t + 10)
else:
    for t in range(0, int(elapsed) + 1, 300):
        if t < elapsed:
            summarize(t, t, min(t + 300, elapsed))
