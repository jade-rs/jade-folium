"""Repeat the scan round trip and sample RSS on macOS. See docs/soak.md."""
import argparse
import csv
from contextlib import contextmanager
import shutil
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


def stage_worker(source, folder):
    # A live executable can fault on its own code after a removable build
    # volume disappears. Keep the supervisor on the startup volume.
    binary = folder / "soak"
    shutil.copyfile(source, binary)
    binary.chmod(0o700)
    return binary


def stage_runtime(folder, model):
    # Use independent copies so removing the build volume cannot invalidate
    # executable mappings in children that are already running.
    runtime = Path("ocr/runtime")
    target = folder / "ocr"
    (target / "release").mkdir(parents=True)
    shutil.copy(runtime / "release/ndlocr-lite-rs", target / "release")
    shutil.copytree(runtime / "models", target / "models")
    translation = folder / "translation"
    translation.mkdir()
    name = {"standard": "Hy-MT3-1.8B-Q4_K_M.gguf",
            "compact": "Hy-MT3-1.8B.i1-IQ3_XS.gguf"}[model]
    for file in ("llama-completion", name):
        shutil.copy(Path("translation") / file, translation)
    subprocess.run(["swiftc", "-O", "crates/folium-pdf/src/Pdf.swift",
                    "-o", folder / "folium-pdf"], check=True)


@contextmanager
def gpu_recording(sampler, output):
    if sampler is None:
        yield
        return
    path = output / "gpu.csv"
    with path.open("xb") as stream, subprocess.Popen([sampler], stdout=stream) as gpu:
        try:
            # Include a baseline and sample the return to idle.
            time.sleep(15)
            if gpu.poll() is not None or not path.stat().st_size:
                raise RuntimeError("GPU sampler failed to start")
            yield
            time.sleep(15)
            if gpu.poll() is not None:
                raise RuntimeError("GPU sampler stopped early")
        finally:
            gpu.terminate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for logs")
    parser.add_argument("--seconds", type=int, default=1800)
    parser.add_argument("--gpu-sampler", type=Path, help="compiled scripts/gpu-sample.c")
    parser.add_argument("--model", choices=["standard", "compact"], default="standard")
    parser.add_argument("--stage-runtime", action="store_true",
                        help="copy OCR, translation and PDF helpers to the startup volume")
    parser.add_argument("--min-documents", type=int, default=1)
    args = parser.parse_args()
    if args.min_documents < 1:
        parser.error("--min-documents must be positive")
    sampler = args.gpu_sampler.resolve(strict=True) if args.gpu_sampler else None
    if args.seconds < 1:
        parser.error("--seconds must be positive")
    output = args.output.resolve()
    output.mkdir()
    os.chdir(Path(__file__).resolve().parents[1])
    env = os.environ.copy()
    env.pop("FOLIUM_DISTRIBUTION", None)
    if args.stage_runtime:
        env["FOLIUM_DISTRIBUTION"] = "1"
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "folium",
                    "--example", "soak"], check=True, env=env)
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
        folder = Path(tmp)
        binary = stage_worker("target/release/examples/soak", folder)
        if args.stage_runtime:
            stage_runtime(folder, args.model)
            if sampler:
                sampler = Path(shutil.copy(sampler, folder / "gpu-sample"))
        pdf = folder / "scan.pdf"
        subprocess.run(["swiftc", "-O", "scripts/scan-memory.swift",
                        "-o", folder / "create"], check=True)
        subprocess.run([folder / "create", pdf], check=True)
        print("bytes per PDF", pdf.stat().st_size, flush=True)
        with gpu_recording(sampler, output), \
                (output / "iterations.log").open("x") as log, \
                (output / "samples.csv").open("x", newline="") as samples:
            cmd = [binary, pdf, str(args.seconds), output / "stop",
                   args.model, str(args.min_documents)]
            with subprocess.Popen(cmd, stdout=log, cwd=folder) as worker:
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
