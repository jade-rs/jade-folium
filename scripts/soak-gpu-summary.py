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
parser.add_argument("--parent", action="store_true",
                    help="include post-drop RSS, heap and physical footprint with --boundaries")
args = parser.parse_args()
if args.parent and not args.boundaries:
    parser.error("--parent requires --boundaries")

with (args.soak / "samples.csv").open() as stream:
    start = float(next(csv.DictReader(stream))["epoch_s"])
with (args.soak / "iterations.log").open() as stream:
    next(stream)
    documents = list(csv.reader(stream))
    if args.parent and any(len(row) != 6 or row[0] != str(i)
                           for i, row in enumerate(documents, 1)):
        raise SystemExit("Expected sequential iterations including physical footprint.")
    completed = [float(row[1]) for row in documents]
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
    parent = []
    if args.parent:
        parent = documents[label - 1][1:] if label else [""] * 5
    print(label, *parent, len(window), *metrics, sep=",")


label = "document" if args.boundaries else "seconds"
if args.parent:
    label += ",elapsed_s,parent_rss_kib,heap_used_bytes,heap_allocated_bytes,footprint_bytes"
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
