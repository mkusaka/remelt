"""Create a deterministic Linux CLI archive from an explicit file list."""
import gzip
import io
from pathlib import Path
import subprocess
import sys
import tarfile


def package(binary, source, output):
    version = subprocess.check_output([binary, "--version"])
    payload = {
        "LICENSE": (0o644, (source / "LICENSE").read_bytes()),
        "SECURITY.md": (0o644, (source / "SECURITY.md").read_bytes()),
        "VERSION": (0o644, version),
        "remelt": (0o755, binary.read_bytes()),
    }
    with output.open("xb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as stream:
            with tarfile.open(fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT) as tar:
                for name, (mode, data) in payload.items():
                    entry = tarfile.TarInfo(f"remelt/{name}")
                    entry.mode = mode
                    entry.size = len(data)
                    tar.addfile(entry, io.BytesIO(data))


if __name__ == "__main__":
    package(*map(Path, sys.argv[1:]))
