"""Summarize sampled process peaks from one completed scripts/soak.py run."""
import argparse
from collections import defaultdict
import csv
from pathlib import Path
from statistics import median
import sys


def summarize(rows):
    # A PID can be reused. A gap in observations starts a new process.
    active = {}
    peaks = defaultdict(list)
    previous = None
    current = set()
    for row in rows:
        if row["epoch_s"] != previous:
            active = {pid: instance for pid, instance in active.items() if pid in current}
            current = set()
            previous = row["epoch_s"]
        pid = row["pid"]
        name = row["command"].strip("()")
        if name == "<defunct>":
            continue
        current.add(pid)
        if pid not in active or active[pid][0] != name:
            peaks[name].append(0)
            active[pid] = name, len(peaks[name]) - 1
        index = active[pid][1]
        peaks[name][index] = max(peaks[name][index], int(row["rss_kib"]))
    for name, values in sorted(peaks.items()):
        yield (name, len(values), f"{median(values)/1024:.2f}", f"{max(values)/1024:.2f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soak", type=Path, help="directory produced by scripts/soak.py")
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["command", "observed_processes", "median_peak_mib", "max_peak_mib"])
    with (args.soak / "samples.csv").open() as stream:
        writer.writerows(summarize(csv.DictReader(stream)))
