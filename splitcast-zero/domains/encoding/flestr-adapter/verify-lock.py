#!/usr/bin/env python3
"""Reject dependency resolution drift relative to the pinned upstream lock."""
from pathlib import Path
import tomllib

base = Path(__file__).resolve().parent
def packages(path):
    with path.open("rb") as f:
        return {
            (p["name"], p["version"], p["source"], p.get("checksum"))
            for p in tomllib.load(f)["package"] if "source" in p
        }
unexpected = packages(base / "upstream/Cargo.lock") - packages(base / "upstream/Cargo.lock.pinned")
if unexpected:
    raise SystemExit("Unpinned dependency resolution: " + repr(sorted(unexpected)))
print("Third-party dependency resolution is a subset of the pinned upstream lock")
