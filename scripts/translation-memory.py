"""Compare peak RSS and reported buffers using only synthetic input on macOS."""
import pathlib
import re
import subprocess

root = pathlib.Path(__file__).resolve().parents[1] / "translation"
model = root / "Hy-MT3-1.8B-Q4_K_M.gguf"
prompt = ("Translate the following text into English. Note that you should only output "
          "the translated result without any additional explanation:\n\n契約金額:120,000円")


def measure(context, batch):
    proc = subprocess.run([
        "/usr/bin/time", "-l", root / "llama-completion", "--model", model,
        "--file", "/dev/stdin", "--no-escape", "--jinja", "--single-turn",
        "--no-display-prompt", "--offline", "--no-warmup", "--temp", "0",
        "--ctx-size", str(context), "--predict", str(context // 2), "-v",
        *batch,
    ], env={}, input=prompt.encode(), capture_output=True, check=True)
    log = proc.stderr.decode(errors="replace")
    rss = int(re.search(r"(\d+)\s+maximum resident set size", log)[1])
    print(f"context={context} peak={rss / 2**20:.2f} MiB", flush=True)
    for line in log.splitlines():
        if "MTL0" in line and "buffer size =" in line and " 0.00 MiB" not in line:
            print(line, flush=True)
    if not proc.stdout.rstrip().endswith(b" [end of text]"):
        raise ValueError("incomplete translation")
    return proc.stdout


for i in range(3):
    before = measure(16384, [])
    after = measure(1024, ["-b", "128", "-ub", "128"])
    if before != after:
        raise ValueError("translation changed")
