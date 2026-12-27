#!/usr/bin/env python3
"""Makes the pictures of the repository page again: `python3 tools/showcase/make.py [name ...]`.

1. `capture_showcase` (`crates/tg-app-window/src/window/showcase_shots.rs`) draws the raw windows, 2880x1800, into
   `target/showcase`. With names (`main night`) only those are drawn again.
2. `frame.py` puts them into frames: `assets/screenshots/*.webp`.
3. `credits.py` writes `assets/showcase/CREDITS.md`.

Needs what the tests need (FFmpeg variables, see `tools/check.py`), a Vulkan or DirectX driver (a software one is
enough) and Python with Pillow. Nothing is loaded from the network.
"""

import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent


def main():
    env = os.environ | {
        "RUSTGRAM_SHOWCASE_DIR": str(ROOT / "target" / "showcase"),
        "RUSTGRAM_SHOWCASE_ONLY": ",".join(sys.argv[1:]),
        "RUST_MIN_STACK": os.environ.get("RUST_MIN_STACK", "16777216"),
    }
    test = ["cargo", "test", "-p", "tg-app-window", "--lib", "capture_showcase", "--", "--ignored", "--nocapture"]
    subprocess.run(test, cwd=ROOT, env=env, check=True)
    for script in ("frame.py", "credits.py"):
        subprocess.run([sys.executable, str(HERE / script)], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
