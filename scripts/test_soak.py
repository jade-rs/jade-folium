"""Check the measurement harness without disconnecting storage or loading models."""
import csv
from contextlib import chdir
from unittest.mock import patch
from pathlib import Path
import sys
import subprocess
import tempfile
import unittest

from soak import stage_worker, stage_runtime


class WorkerLocation(unittest.TestCase):
    def test_detached_source(self):
        with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
            folder = Path(tmp)
            source = folder / "build" / "worker"
            source.parent.mkdir()
            source.write_text('#!/bin/sh\necho "$1"\n')
            staged = stage_worker(source, folder)
            self.assertFalse(source.samefile(staged))
            source.parent.rename(folder / "offline")
            self.assertEqual(
                subprocess.check_output([staged, "still running"], cwd=folder),
                b"still running\n",
            )

    def test_runtime_copies_selected_model_and_resolves_symlinks(self):
        with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
            base = Path(tmp)
            source = base / "build"
            staged = base / "staged"
            source.mkdir()
            name = "Hy-MT3-1.8B.i1-IQ3_XS.gguf"
            paths = ["ocr/release/ndlocr-lite-rs", "ocr/models/weights",
                     "translation/llama-completion", f"translation/{name}"]
            with chdir(source), patch("soak.subprocess.run") as compile_pdf:
                for item in paths:
                    path = Path(item.replace("ocr/", "ocr/runtime/"))
                    path.parent.mkdir(parents=True, exist_ok=True)
                    original = Path(path.name)
                    original.write_text(item)
                    path.symlink_to(original.resolve())
                stage_runtime(staged, "compact")
                self.assertEqual(compile_pdf.call_args.args[0][-1], staged / "folium-pdf")
            source.rename(base / "offline")
            for item in paths:
                self.assertEqual((staged / item).read_text(), item)


class Summary(unittest.TestCase):
    def test_rss_groups_by_process_and_handles_pid_reuse(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            (folder / "samples.csv").write_text(
                "epoch_s,pid,ppid,rss_kib,command\n"
                "1,3,1,1024,ocr\n1,4,1,4096,ocr\n2,3,1,2048,ocr\n"
                "3,3,1,0,<defunct>\n4,3,1,6144,(ocr)\n")
            cmd = [sys.executable, Path(__file__).with_name("soak-rss-summary.py"), folder]
            rows = subprocess.check_output(cmd, text=True).splitlines()
            self.assertEqual(rows[1:], ["ocr,3,4.00,6.00"])

    def test_parent_samples_match_document_boundaries(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            (folder / "samples.csv").write_text("epoch_s,pid\n100,42\n")
            gpu = folder / "gpu.csv"
            gpu.write_text("unix,allocated,in_use\n" + "".join(
                f"{i},2097152,1048576\n" for i in range(90, 145)))
            log = folder / "iterations.log"
            log.write_text("pid=42\n1,15.500,100,200,300,400\n2,31.000,101,201,301,401\n")
            cmd = [sys.executable, Path(__file__).with_name("soak-gpu-summary.py"),
                   folder, gpu, "--boundaries", "--parent"]
            rows = list(csv.DictReader(subprocess.check_output(cmd, text=True).splitlines()))
            self.assertEqual([row["footprint_bytes"] for row in rows], ["", "400", "401"])
            self.assertEqual(rows[1]["heap_used_bytes"], "200")
            self.assertEqual(rows[2]["in_use_median_mib"], "1.00")
            log.write_text("pid=42\n1,15.500,100,200\n")
            self.assertNotEqual(subprocess.run(cmd, capture_output=True).returncode, 0)
            self.assertIn("document,samples", subprocess.check_output(cmd[:-1], text=True))


if __name__ == "__main__":
    unittest.main()
