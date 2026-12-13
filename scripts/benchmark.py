#!/usr/bin/env python3
"""Time rustfind on a generated directory tree using only the Python standard library."""

import argparse
import json
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be at least 1")
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/rustfind"))
    parser.add_argument("--dirs", type=positive, default=100)
    parser.add_argument("--files-per-dir", type=positive, default=100)
    parser.add_argument("--runs", type=positive, default=5)
    args = parser.parse_args()
    binary = args.binary.resolve()
    if not binary.is_file():
        parser.error("release binary not found; run cargo build --release --locked")

    with tempfile.TemporaryDirectory(prefix="rustfind-bench-") as directory:
        root = Path(directory)
        for i in range(args.dirs):
            folder = root / f"group-{i // 100}" / f"dir-{i}"
            folder.mkdir(parents=True)
            for j in range(args.files_per_dir):
                (folder / f"entry-{j}.txt").touch()
        command = [str(binary), str(root), "--ext", "txt", "--json"]
        warmup = subprocess.run(command, check=True, stdout=subprocess.PIPE)
        expected = args.dirs * args.files_per_dir
        if len(json.loads(warmup.stdout)) != expected:
            raise SystemExit("benchmark stopped: warm-up did not find every fixture file")
        samples = []
        for _ in range(args.runs):
            started = time.perf_counter()
            subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
            samples.append(time.perf_counter() - started)

    print(f"Synthetic fixture: {expected:,} files across {args.dirs:,} leaf directories")
    print(f"Warm-cache runs: {args.runs}; median {statistics.median(samples) * 1000:.2f} ms")
    print("Samples (ms): " + ", ".join(f"{sample * 1000:.2f}" for sample in samples))


if __name__ == "__main__":
    main()
