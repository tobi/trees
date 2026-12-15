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


def capture(args, binary, path, view, trees):
    env = dict(os.environ, TREEGEN_BACKEND="gpu", TREEGEN_UNCAPPED="0" if args.fifo else "1",
               TREEGEN_BENCH=str(path), TREEGEN_FRAMES=str(args.frames),
               TREEGEN_WARMUP=str(args.warmup), TREEGEN_STEP_METRES=str(args.step),
               TREEGEN_NO_TREES="0" if trees else "1")
    subprocess.run([binary.resolve(), "--view", view], env=env, cwd=ROOT, check=True)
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
    if not all(0 < ms < math.inf for ms in report["frame_intervals_ms"]):
        raise ValueError(f"{path.name} has invalid frame times")
    for key in ("mean_frame_ms", "p95_ms"):
        if not 0 < report[key] < math.inf:
            raise ValueError(f"{path.name} has invalid {key}")
    return report


def describe(full):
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


def summarize(reports):
    full, racing, bare = reports
    describe(full)
    print("View         Mean ms    P95 ms       FPS    P95 headroom ms")
    for (label, _, _), report in zip(CASES, reports):
        mean, p95 = report["mean_frame_ms"], report["p95_ms"]
        print(f"{label:10} {mean:9.3f} {p95:9.3f} {1000/mean:9.1f} {BUDGET-p95:+18.3f}")
    a, b, c = (r["mean_frame_ms"] for r in (full, racing, bare))
    print(f"\nFull / racing mean time = {a/b:.2f}x   "
          f"P95 ratio = {full['p95_ms']/racing['p95_ms']:.2f}x")
    print(f"Racing / no-trees mean time = {b/c:.2f}x   "
          f"Trees-on minus trees-off = {b-c:+.3f} ms/frame (includes run-to-run noise)")


def compare(reports):
    def merged(name):
        # Nearest-rank P95 over all intervals, never an average of two percentiles.
        samples = reports[name]["frame_intervals_ms"] + reports["reverse-" + name]["frame_intervals_ms"]
        n = len(samples)
        return math.fsum(samples) / n, sorted(samples)[(95 * n + 99) // 100 - 1]

    describe(reports["before-full"])
    print("Mean and P95 combine two trials per build in opposite orders. Ratios use before / after.")
    print("View        Before ms   After ms    Speed   Before P95 ms   After P95 ms    P95 ratio")
    for label, _, _ in CASES:
        old, old_p95 = merged("before-" + label)
        new, new_p95 = merged("after-" + label)
        print(f"{label:10} {old:10.3f} {new:10.3f} {old/new:7.2f}x "
              f"{old_p95:14.3f} {new_p95:14.3f} {old_p95/new_p95:11.2f}x")


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.ArgumentDefaultsHelpFormatter)
    parser.add_argument("--binary", type=Path, default=BINARY, help="native executable")
    parser.add_argument("--baseline-binary", type=Path,
                        help="compare this older executable with --binary in both run orders")
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "track-bench",
                        help="directory for raw reports, prefixed [reverse-]before-/after- when comparing")
    parser.add_argument("--frames", type=int, default=240, help="measured frames per run")
    parser.add_argument("--warmup", type=int, default=60, help="warmup frames per run")
    parser.add_argument("--fifo", action="store_true", help="keep display pacing enabled")
    parser.add_argument("--step", type=float, default=0.5, help="metres per frame, 0 for fixed")
    args = parser.parse_args()
    if args.frames < 1 or args.warmup < 0 or not 0 <= args.step < math.inf:
        parser.error("frames must be positive and warmup and step must be finite and nonnegative")

    builds = [("", args.binary)]
    if args.baseline_binary:
        builds = [("before-", args.baseline_binary), ("after-", args.binary)]
    runs = [(prefix + label, binary, view, trees) for prefix, binary in builds
            for label, view, trees in CASES]
    if args.baseline_binary:
        runs += [("reverse-" + name, *params) for name, *params in reversed(runs)]
    args.out.mkdir(parents=True, exist_ok=True)
    # Stage a fresh set so a failed capture cannot silently reuse an older report.
    with TemporaryDirectory(dir=args.out.resolve()) as temp:
        reports = {}
        for label, binary, view, trees in runs:
            print(f"Running {label}…", flush=True)
            report = capture(args, binary, Path(temp) / f"{label}.json", view, trees)
            if reports:
                first = runs[0][0]
                for key in MATCH:
                    if report[key] != reports[first][key]:
                        raise ValueError(f"{label} and {first} differ in {key}. Cannot compare.")
            reports[label] = report
        if args.baseline_binary:
            compare(reports)
        else:
            summarize(list(reports.values()))
        for path in Path(temp).glob("*.json"):
            path.replace(args.out / path.name)
        print(f"\nReports saved in {args.out}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError, KeyError, TypeError, ValueError) as error:
        sys.exit(f"Benchmark failed ({error})")
