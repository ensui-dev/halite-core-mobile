#!/usr/bin/env python3
"""Time until a prototype's content is on screen, from a screen recording of the launch:
the same yardstick for apps that draw their own surface and WebView apps (whose first
frame can come before the page has rendered).

    python3 -I time_to_content.py <package/activity> [--runs 5]

For each run: force-stop, record the screen, launch. In the video, t0 is the first frame
that differs from the home screen (the launch animation starts), t1 the first frame whose
content area matches the settled screen (the codes list, below the countdown bar). The
result is t1 − t0 in ms, median over runs. Resolution is the recording's frame interval.
"""

import argparse
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

SDK = os.environ.get("ANDROID_HOME", os.path.expanduser("~/Android/Sdk"))
ADB = shutil.which("adb", path=f"{SDK}/platform-tools") or "adb"
W, H = 90, 160  # frames are compared at this size, in grey


def adb(*args):
    return subprocess.run([ADB, *args], capture_output=True, text=True, check=False).stdout


def frames(video):
    """(pts seconds, grey bytes) for every frame."""
    proc = subprocess.run(
        ["ffmpeg", "-v", "info", "-i", video, "-vf", f"scale={W}:{H},showinfo", "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "gray", "-"],
        capture_output=True, check=True,
    )
    times = [float(t) for t in re.findall(rb"pts_time:([0-9.]+)", proc.stderr)]
    size = W * H
    data = proc.stdout
    return [(times[i], data[i * size:(i + 1) * size]) for i in range(min(len(times), len(data) // size))]


def diff(a, b, rows=None):
    lo, hi = rows or (0, H)
    sa, sb = a[lo * W:hi * W], b[lo * W:hi * W]
    return sum(abs(x - y) for x, y in zip(sa, sb)) / max(1, len(sa))


def one_run(component, workdir, i):
    pkg = component.split("/")[0]
    adb("shell", "am", "force-stop", pkg)
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(2)
    remote = f"/sdcard/ttc-{i}.mp4"
    rec = subprocess.Popen([ADB, "shell", "screenrecord", "--time-limit", "5", "--bit-rate", "8000000", remote])
    time.sleep(1.0)
    adb("shell", "am", "start", "-n", component)
    rec.wait()
    local = os.path.join(workdir, f"ttc-{i}.mp4")
    adb("pull", remote, local)
    adb("shell", "rm", "-f", remote)
    fs = frames(local)
    if len(fs) < 3:
        return None
    home, settled = fs[0][1], fs[-1][1]
    t0 = next((t for t, f in fs if diff(f, home) > 2.0), None)
    # Content area: below the top bar and countdown (about the top 12%) to above the nav bar.
    content = (int(H * 0.12), int(H * 0.92))
    t1 = next((t for t, f in fs if t0 is not None and t > t0 and diff(f, settled, content) < 1.0), None)
    if t0 is None or t1 is None:
        return None
    return round((t1 - t0) * 1000)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("component")
    ap.add_argument("--runs", type=int, default=5)
    args = ap.parse_args()
    with tempfile.TemporaryDirectory() as d:
        results = [one_run(args.component, d, i) for i in range(args.runs)]
    ok = [r for r in results if r is not None]
    print({"component": args.component, "time_to_content_ms_runs": results, "time_to_content_ms_median": statistics.median(ok) if ok else None})
    if not ok:
        sys.exit(1)


if __name__ == "__main__":
    main()
