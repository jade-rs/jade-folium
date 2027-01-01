"""Print a PDF with its streams inflated, and its UTF-16 and hexadecimal strings decoded."""
import re
import sys
import zlib

data = open(sys.argv[1], "rb").read()
parts = [re.sub(rb"stream\r?\n.*?endstream", b"", data, flags=re.S)]
for stream in re.findall(rb"stream\r?\n(.*?)endstream", data, flags=re.S):
    try:
        parts.append(zlib.decompressobj().decompress(stream))
    except zlib.error:
        parts.append(stream)
out = []
for part in parts:
    out.append(part.decode("latin-1"))
    for text in re.findall(rb"<([0-9A-Fa-f\s]+)>", part):
        raw = bytes.fromhex(re.sub(rb"\s", b"", text).decode().ljust(2, "0")[: len(re.sub(rb"\s", b"", text)) // 2 * 2])
        out.append(raw.decode("utf-16-be" if raw[:2] == b"\xfe\xff" else "latin-1", "replace"))
    if b"\0" in part:
        out.append(part.replace(b"\0", b"").decode("latin-1"))
sys.stdout.buffer.write("\n".join(out).encode("utf-8", "replace"))
