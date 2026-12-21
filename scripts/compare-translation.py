"""Compare two Hy-MT3 profiles using synthetic text only (macOS)."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1] / "translation"
PAIRS = [
    ("契約金額は120,000円です。", "The contract amount is 120,000 yen."),
    ("支払期限は2027年1月31日です。", "Payment is due on January 31, 2027."),
    ("事前の書面による承諾なく、第三者に開示してはならない。",
     "Do not disclose this information to third parties without prior written consent."),
    ("この契約は自動更新されません。", "This contract will not renew automatically."),
    ("請求書番号：AB-2048", "Invoice number: AB-2048"),
    ("消費税は含まれていません。", "Consumption tax is not included."),
]


def measure(runner, path, compact, direction, optimize, verbose):
    language = ("English", "Japanese")[direction]
    lines = "\n".join(f"[{i}] {pair[direction]}" for i, pair in enumerate(PAIRS, 1))
    prompt = (f"Translate the following text into {language}. Note that you should only "
              f"output the translated result without any additional explanation:\n\n{lines}")
    context = max(1024, 1 << (2 * (len(prompt.encode()) + 128) - 1).bit_length())
    mode = "mmap" if path.stat().st_dev == os.stat("/System/Volumes/Data").st_dev else "none"
    cmd = ["/usr/bin/time", "-l", runner, "--model", path, "--file", "/dev/stdin",
           "--no-escape", "--jinja", "--single-turn", "--no-display-prompt",
           "--offline", "--no-warmup", "--temp", "0", "--ctx-size", str(context),
           "--predict", str(context // 2), "-b", "128", "-ub", "128", "--load-mode", mode, "-v"]
    if compact:
        cmd.extend(["--override-kv", "tokenizer.ggml.eos_token_id=int:120020"])
    env = {"FOLIUM_HY_MT3": "1", "FOLIUM_FIRST_PASS": "1"} if optimize else {}
    start = time.monotonic()
    out = subprocess.run(cmd, env=env, input=prompt.encode(), capture_output=True,
                         check=True, timeout=180)
    elapsed = time.monotonic() - start
    log = out.stderr.decode(errors="replace")
    rss, footprint = [int(re.search(r"(\d+)\s+" + key, log)[1]) / 2**20
                      for key in ("maximum resident set size", "peak memory footprint")]
    kv = re.findall(r"MTL0 KV buffer size =\s+([0-9.]+) MiB", log)
    generated = re.search(r"generate: n_ctx = (\d+),", log)
    if optimize and (not generated or int(generated[1]) >= context):
        raise RuntimeError("Runner did not resize the context. Check the fork build.")
    text = out.stdout.decode().strip()
    if not text.endswith(" [end of text]") or not all(
            line.strip().startswith(f"[{i}]") for i, line in enumerate(text.splitlines(), 1)
    ) or len(text.splitlines()) != len(PAIRS):
        raise RuntimeError(f"Incomplete translation: {text}")
    print("IQ3" if compact else "Q4", language, mode, "fork" if optimize else "base",
          f"{rss:.2f}", f"{footprint:.2f}", kv[-1] if kv else "-", f"{elapsed:.2f}",
          hashlib.sha256(out.stdout).hexdigest()[:12], sep=",", flush=True)
    if verbose:
        print(text, flush=True)
    return out.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fork", type=Path, help="compare the same patched executable with its switches off/on")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--text", action="store_true")
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("--repeat must be positive")
    runner = args.fork or ROOT / "llama-completion"
    print("model,target,load,profile,rss_mib,footprint_mib,kv_mib,seconds,sha256_prefix")
    for i in range(args.repeat):
        for compact, file in enumerate(("Hy-MT3-1.8B-Q4_K_M.gguf", "Hy-MT3-1.8B.i1-IQ3_XS.gguf")):
            for direction in (0, 1):
                modes = [False, True] if args.fork else [False]
                if i % 2:
                    modes.reverse()
                outputs = [measure(runner, (ROOT / file).resolve(strict=True), compact,
                                   direction, opt, args.text) for opt in modes]
                if len(set(outputs)) != 1:
                    raise RuntimeError("Translation changed between configurations")


if __name__ == "__main__":
    main()
