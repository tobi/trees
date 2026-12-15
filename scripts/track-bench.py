#!/usr/bin/env python3
"""Compare native full, racing and trees-off frame times on the same route."""

import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target" / "release" / ("treegen.exe" if os.name == "nt" else "treegen")
CASES = (
    ("full", "trackside", True),
    ("racing", "racing", True),
    ("no-trees", "racing", False),
)
MATCH = ("renderer", "width", "height", "present_mode", "camera", "warmup_frames",
         "gpu_group_placements", "analytic_road")
BUDGET = 1000 / 120


def capture(args, path, view, trees):
    env = dict(os.environ, TREEGEN_BACKEND="gpu", TREEGEN_UNCAPPED="0" if args.fifo else "1",
               TREEGEN_BENCH=str(path), TREEGEN_FRAMES=str(args.frames),
               TREEGEN_WARMUP=str(args.warmup), TREEGEN_STEP_METRES=str(args.step),
               TREEGEN_NO_TREES="0" if trees else "1")
    subprocess.run([args.binary.resolve(), "--view", view], env=env, cwd=ROOT, check=True)
    report = json.loads(path.read_text(encoding="utf-8"))
    expected = {
        "schema": "treegen-trackside-v1", "backend": "gpu",
        "mode": "full" if view == "trackside" else "racing",
        "msaa_samples": 4 if view == "trackside" else 1,
        "frames": args.frames, "requested_warmup_frames": args.warmup,
    }
    for key, value in expected.items():
        if report[key] != value:
            raise ValueError(f"{path.name} expected {key}={value}, got {report[key]}")
    if report["trees_enabled"] is not trees:
        raise ValueError(f"{path.name} expected trees_enabled={trees}")
    if not math.isclose(report["camera"]["step_metres"], args.step, rel_tol=1e-6):
        raise ValueError(f"{path.name} has an unexpected camera step")
    if len(report["frame_intervals_ms"]) != args.frames:
        raise ValueError(f"{path.name} has incomplete samples")
    for key in ("mean_frame_ms", "p95_ms"):
        if not 0 < report[key] < math.inf:
            raise ValueError(f"{path.name} has invalid {key}")
    return report


def summarize(reports):
    full, racing, bare = reports
    gpu = full["renderer"]
    print(f"\n{gpu['name']} ({gpu['backend']})   {full['width']}x{full['height']}   "
          f"{full['present_mode']}   {full['frames']} frames   "
          f"{full['camera']['step_metres']:g} m/frame")
    software = ("llvmpipe", "lavapipe", "swiftshader", "software", "basic render driver")
    if gpu["device_type"].lower() == "cpu" or any(s in str(gpu).lower() for s in software):
        print("WARNING  Software adapter. Use these timings for validation only.")
    if gpu["debug_assertions"]:
        print("WARNING  Debug assertions enabled. Use a release build for performance tests.")
    print(f"\nWhole-frame intervals including HUD and display waits. "
          f"120 FPS budget = {BUDGET:.3f} ms.")
    print("View         Mean ms    P95 ms       FPS    P95 headroom ms")
    for (label, _, _), report in zip(CASES, reports):
        mean, p95 = report["mean_frame_ms"], report["p95_ms"]
        print(f"{label:10} {mean:9.3f} {p95:9.3f} {1000/mean:9.1f} {BUDGET-p95:+18.3f}")
    a, b, c = (r["mean_frame_ms"] for r in (full, racing, bare))
    print(f"\nFull / racing mean time = {a/b:.2f}x   "
          f"P95 ratio = {full['p95_ms']/racing['p95_ms']:.2f}x")
    print(f"Racing / no-trees mean time = {b/c:.2f}x   "
          f"Trees-on minus trees-off = {b-c:+.3f} ms/frame (includes run-to-run noise)")


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.ArgumentDefaultsHelpFormatter)
    parser.add_argument("--binary", type=Path, default=BINARY, help="native executable")
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "track-bench",
                        help="directory for full.json, racing.json and no-trees.json")
    parser.add_argument("--frames", type=int, default=240, help="measured frames per run")
    parser.add_argument("--warmup", type=int, default=60, help="warmup frames per run")
    parser.add_argument("--fifo", action="store_true", help="keep display pacing enabled")
    parser.add_argument("--step", type=float, default=0.5, help="metres per frame, 0 for fixed")
    args = parser.parse_args()
    if args.frames < 1 or args.warmup < 0 or not 0 <= args.step < math.inf:
        parser.error("frames must be positive and warmup and step must be finite and nonnegative")

    args.out.mkdir(parents=True, exist_ok=True)
    # Stage a fresh set so a failed capture cannot silently reuse an older report.
    with TemporaryDirectory(dir=args.out.resolve()) as temp:
        reports = []
        for label, view, trees in CASES:
            print(f"Running {label}…", flush=True)
            report = capture(args, Path(temp) / f"{label}.json", view, trees)
            if reports:
                for key in MATCH:
                    if report[key] != reports[0][key]:
                        raise ValueError(f"{label} and full differ in {key}. Cannot compare.")
            reports.append(report)
        summarize(reports)
        for path in Path(temp).glob("*.json"):
            path.replace(args.out / path.name)
        print(f"\nReports saved in {args.out}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError, KeyError, TypeError, ValueError) as error:
        sys.exit(f"Benchmark failed ({error})")
