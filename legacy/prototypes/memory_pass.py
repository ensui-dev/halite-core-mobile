#!/usr/bin/env python3
"""Fair memory comparison: before each reading, stop every prototype; alternate the apps;
three rounds. Uses measure.py's memory() (median of 3 samples, renderer included)."""
import json, statistics, sys
sys.path.insert(0, ".")
import measure  # noqa: E402

APPS = {
    "slint": "dev.ensui.halite.proto.slint/android.app.NativeActivity",
    "dioxus": "dev.ensui.halite.proto.dioxus/dev.dioxus.main.MainActivity",
    "tauri": "dev.ensui.halite.proto.tauri/.MainActivity",
}
results = {k: [] for k in APPS}
for _ in range(3):
    for name, comp in APPS.items():
        for other in APPS.values():
            measure.adb("shell", "am", "force-stop", other.split("/")[0])
        m = measure.memory(comp)
        results[name].append(m["total_pss_kb"])
        print(name, m, flush=True)
summary = {k: {"total_pss_kb_runs": v, "total_pss_kb_median": statistics.median(v)} for k, v in results.items()}
print(json.dumps(summary, indent=2))
json.dump(summary, open("results/memory-pass.json", "w"), indent=2)
