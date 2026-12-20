"""Compare peak RSS and reported buffers using only synthetic input on macOS."""
import argparse
import pathlib
import re
import subprocess

root = pathlib.Path(__file__).resolve().parents[1] / "translation"
model = root / "Hy-MT3-1.8B-Q4_K_M.gguf"
prompt = ("Translate the following text into English. Note that you should only output "
          "the translated result without any additional explanation:\n\n契約金額:120,000円")


def measure(context, batch, load_mode):
    proc = subprocess.run([
        "/usr/bin/time", "-l", root / "llama-completion", "--model", model,
        "--file", "/dev/stdin", "--no-escape", "--jinja", "--single-turn",
        "--no-display-prompt", "--offline", "--no-warmup", "--temp", "0",
        "--ctx-size", str(context), "--predict", str(context // 2), "-v",
        "--load-mode", load_mode, *batch,
    ], env={}, input=prompt.encode(), capture_output=True, check=True)
    log = proc.stderr.decode(errors="replace")
    rss = int(re.search(r"(\d+)\s+maximum resident set size", log)[1])
    print(f"load={load_mode} context={context} peak={rss / 2**20:.2f} MiB", flush=True)
    for line in log.splitlines():
        if "MTL0" in line and "buffer size =" in line and " 0.00 MiB" not in line:
            print(line, flush=True)
    if not proc.stdout.rstrip().endswith(b" [end of text]"):
        raise ValueError("incomplete translation")
    return proc.stdout


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--compare-mmap", action="store_true",
                    help="also run the previous memory-mapped configuration")
args = parser.parse_args()
small = ["-b", "128", "-ub", "128"]
for _ in range(3):
    if args.compare_mmap:
        before = measure(16384, [], "mmap")
        previous = measure(1024, small, "mmap")
    after = measure(1024, small, "none")
    if args.compare_mmap and not (before == previous == after):
        raise ValueError("translation changed")
