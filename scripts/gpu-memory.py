"""Sample Apple GPU driver totals. Includes all applications, in bytes."""
import re
import subprocess
import sys
import time

print("unix,allocated,in_use", flush=True)
end = time.monotonic() + int(sys.argv[1])
while time.monotonic() < end:
    raw = subprocess.check_output(["ioreg", "-l", "-w0", "-r", "-c", "IOAccelerator"])
    stats, = [line for line in raw.splitlines() if b'"PerformanceStatistics" =' in line]
    allocated, used = [int(re.search(key + rb'"=(\d+)', stats)[1])
                       for key in (b'Alloc system memory', b'In use system memory')]
    print(int(time.time()), allocated, used, sep=",", flush=True)
    time.sleep(2)
