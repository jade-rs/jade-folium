"""Copy the licenses of Darkline, the crates it patches, and the assets they embed."""
from pathlib import Path
import json
import shutil
import subprocess
import sys

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1"]))
crates = {p["name"]: Path(p["manifest_path"]).parent
          for p in metadata["packages"] if "anomalyco/darkline" in (p["source"] or "")}
# The reader crates share the license at the root of their repository.
crates["darkline"] = crates["reader-core"].parents[1]
for name, folder in crates.items():
    for file in [*folder.glob("LICENSE-*"), *folder.glob("assets/*LICENSE*")]:
        shutil.copyfile(file, out / f"{name}-{file.stem}.txt")
