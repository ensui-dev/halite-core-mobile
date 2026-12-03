#!/usr/bin/env python3
"""Measures a prototype APK on a connected Android device, the same way for every UI stack.

    python3 -I measure.py <apk> [--demo] [--runs 7] [--json out.json]

- size: the APK and its native libraries;
- cold start: `am start -W` after a force-stop (median of --runs), TotalTime in ms;
- memory: total PSS and RSS (dumpsys meminfo) after 5 s idle;
- scrolling (--demo, i.e. an APK built with HALITE_PROTO_DEMO=1 showing 200 accounts):
  SurfaceFlinger's present timestamps for the app's layer during finger drags. Works the
  same for apps drawing through Android views (a WebView) and apps drawing their own
  surface (Slint). A present gap over 1.5 refresh periods counts as dropped frames.

Needs `adb` (ANDROID_HOME/platform-tools or PATH) and `aapt2` from the build-tools.
"""

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
import zipfile

SDK = os.environ.get("ANDROID_HOME", os.path.expanduser("~/Android/Sdk"))
ADB = shutil.which("adb", path=f"{SDK}/platform-tools") or shutil.which("adb") or "adb"
PENDING = 9223372036854775807  # INT64_MAX: a frame not presented yet


def adb(*args, check=True):
    out = subprocess.run([ADB, *args], capture_output=True, text=True, check=False)
    if check and out.returncode != 0:
        sys.exit(f"adb {' '.join(args)} failed: {out.stderr.strip() or out.stdout.strip()}")
    return out.stdout.replace("\r", "")


def package_of(apk):
    tools = sorted(os.listdir(f"{SDK}/build-tools"))
    aapt2 = f"{SDK}/build-tools/{tools[-1]}/aapt2"
    badging = subprocess.run([aapt2, "dump", "badging", apk], capture_output=True, text=True, check=True).stdout
    m = re.search(r"package: name='([^']+)'", badging)
    if not m:
        sys.exit(f"cannot read the package name of {apk}")
    return m.group(1)


def sizes(apk):
    with zipfile.ZipFile(apk) as z:
        libs = sum(i.file_size for i in z.infolist() if i.filename.startswith("lib/"))
        libs_packed = sum(i.compress_size for i in z.infolist() if i.filename.startswith("lib/"))
    return {"apk_bytes": os.path.getsize(apk), "native_libs_bytes": libs, "native_libs_compressed_bytes": libs_packed}


def activity_of(pkg):
    out = adb("shell", "cmd", "package", "resolve-activity", "--brief", "-c", "android.intent.category.LAUNCHER", pkg)
    return out.strip().splitlines()[-1]


def cold_starts(component, runs):
    times = []
    for _ in range(runs):
        adb("shell", "am", "force-stop", component.split("/")[0])
        time.sleep(1.5)
        out = adb("shell", "am", "start", "-W", "-S", "-n", component)
        m = re.search(r"TotalTime: (\d+)", out)
        if m:
            times.append(int(m.group(1)))
        time.sleep(2)
    return {"cold_start_ms_runs": times, "cold_start_ms_median": statistics.median(times) if times else None}


def renderer_pids():
    """PIDs of WebView renderer processes (they run sandboxed, outside the app's own)."""
    out = adb("shell", "ps", "-A", "-o", "PID,NAME")
    return {l.split()[0] for l in out.splitlines()[1:] if "sandboxed_process" in l}


def pss_of(target):
    out = adb("shell", "dumpsys", "meminfo", target, check=False)
    m = re.search(r"TOTAL PSS:\s+(\d+)", out) or re.search(r"^\s+TOTAL\s+(\d+)", out, re.M)
    r = re.search(r"TOTAL RSS:\s+(\d+)", out)
    return (int(m.group(1)) if m else None, int(r.group(1)) if r else None)


def memory(component):
    """Fresh start, 5 s idle, then the median of three samples 2 s apart. A WebView's
    renderer runs in its own sandboxed process; those that appear with the app count too."""
    pkg = component.split("/")[0]
    adb("shell", "am", "force-stop", pkg)
    time.sleep(1.5)
    before = renderer_pids()
    adb("shell", "am", "start", "-W", "-n", component)
    time.sleep(5)
    app, rss, renderer = [], [], []
    for _ in range(3):
        pss, r = pss_of(pkg)
        if pss is not None:
            app.append(pss)
        if r is not None:
            rss.append(r)
        renderer.append(sum(pss_of(pid)[0] or 0 for pid in renderer_pids() - before))
        time.sleep(2)
    app_pss = statistics.median(app) if app else None
    renderer_pss = statistics.median(renderer)
    return {
        "pss_kb": app_pss,
        "rss_kb": statistics.median(rss) if rss else None,
        "webview_renderer_pss_kb": renderer_pss,
        "total_pss_kb": (app_pss or 0) + renderer_pss,
    }


def layer_of(pkg):
    """The layer the app draws into: a SurfaceView if it has one, else its window's
    buffer layer (named `pkg/activity#N`, no prefix). Input sinks and activity records
    hold no buffers."""
    layers = [l.strip() for l in adb("shell", "dumpsys", "SurfaceFlinger", "--list").splitlines()]
    mine = [l for l in layers if pkg in l and not any(s in l for s in ("InputSink", "ActivityRecord", "Background", "Splash"))]
    for l in mine:
        if "SurfaceView" in l:
            return l
    plain = [l for l in mine if l.startswith(pkg)]
    return (plain or mine or [None])[-1]


def screen():
    m = re.search(r"(\d+)x(\d+)", adb("shell", "wm", "size"))
    return (int(m.group(1)), int(m.group(2))) if m else (720, 1280)


def scrolling(pkg, drags=10):
    layer = layer_of(pkg)
    if not layer:
        return {"scroll": f"no SurfaceFlinger layer found for {pkg}"}
    w, h = screen()
    x, top, bottom = w // 2, int(h * 0.30), int(h * 0.80)
    intervals, period = [], None
    for i in range(drags):
        adb("shell", "dumpsys", "SurfaceFlinger", "--latency-clear", layer, check=False)
        (y1, y2) = (bottom, top) if i % 2 == 0 else (top, bottom)
        adb("shell", "input", "swipe", str(x), str(y1), str(x), str(y2), "600")
        time.sleep(0.8)
        lines = adb("shell", "dumpsys", "SurfaceFlinger", "--latency", layer).strip().splitlines()
        if not lines:
            continue
        period = int(lines[0])
        presents = []
        for l in lines[1:]:
            cols = l.split()
            if len(cols) == 3 and cols[1] not in ("0", str(PENDING)):
                presents.append(int(cols[1]))
        presents.sort()
        intervals += [b - a for a, b in zip(presents, presents[1:]) if 0 < b - a < 10 * period]
    if not intervals or not period:
        return {"scroll": "no frames recorded", "layer": layer}
    dropped = sum(max(0, round(d / period) - 1) for d in intervals)
    janky = sum(1 for d in intervals if d > 1.5 * period)
    ms = sorted(d / 1e6 for d in intervals)
    return {
        "layer": layer,
        "refresh_ms": round(period / 1e6, 2),
        "frames": len(intervals),
        "janky_frames": janky,
        "janky_pct": round(100 * janky / len(intervals), 1),
        "dropped_frames": dropped,
        "frame_ms_p50": round(ms[len(ms) // 2], 2),
        "frame_ms_p90": round(ms[int(len(ms) * 0.9)], 2),
        "frame_ms_p99": round(ms[min(len(ms) - 1, int(len(ms) * 0.99))], 2),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("apk")
    ap.add_argument("--demo", action="store_true", help="the APK opens on 200 demo accounts: also measure scrolling")
    ap.add_argument("--runs", type=int, default=7)
    ap.add_argument("--json")
    args = ap.parse_args()

    pkg = package_of(args.apk)
    result = {"apk": os.path.basename(args.apk), "package": pkg, **sizes(args.apk)}
    adb("install", "-r", args.apk)
    component = activity_of(pkg)
    result["activity"] = component
    result.update(cold_starts(component, args.runs))
    result.update(memory(component))
    if args.demo:
        result.update(scrolling(pkg))
    adb("shell", "am", "force-stop", pkg)
    print(json.dumps(result, indent=2))
    if args.json:
        with open(args.json, "w", encoding="utf-8") as f:
            json.dump(result, f, indent=2)


if __name__ == "__main__":
    main()
