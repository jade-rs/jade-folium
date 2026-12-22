"""Check the measurement harness without disconnecting storage or loading models."""
import csv
from pathlib import Path
import sys
import subprocess
import tempfile
import unittest

from soak import stage_worker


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


class Summary(unittest.TestCase):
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
