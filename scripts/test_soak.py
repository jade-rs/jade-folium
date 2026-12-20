"""Check the measurement harness without disconnecting storage or loading models."""
from pathlib import Path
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


if __name__ == "__main__":
    unittest.main()
