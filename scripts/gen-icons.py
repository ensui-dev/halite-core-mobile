#!/usr/bin/env python3
"""Generates the suite's in-app icons for Android and iOS from the vendored Phosphor SVGs (design D19).

  scripts/gen-icons.py

Reads design/icons/phosphor/<style>/<name>.svg (Phosphor core, MIT; design/icons/phosphor/SOURCE
names the version; Fill and Bold files are <name>-fill.svg, <name>-bold.svg) for the icons listed in ICONS. Icons Phosphor
lacks are drawn here from Phosphor's own parts (COMPOSED) and written to design/icons/halite/ as
SVGs, so the drawing can be reviewed and reused on iOS. Then it writes:

  android/halite-ui-android/src/main/kotlin/sh/halite/ui/HaliteIcons.kt
      one Compose ImageVector per icon (24 dp, Phosphor's 256 grid), built once on first use;
  apple/Sources/HaliteUI/HaliteIcons.swift
      the same icons for SwiftUI: each path as absolute move/line/cubic/close commands
      (scripts/svgpath.py turns arcs and quadratics into cubics, so the Swift side reads only
      those four), drawn by HaliteIconView;
  android/halite-ui-android/src/main/assets/halite/licences-icons.json
  apple/Sources/HaliteUI/Resources/licences-icons.json
      the "Icons" section of every app's open-source notices (format 1, as the Rust tool and the
      Gradle plugin write it: the same tidying and text ids, so the Licences screen stores the
      MIT text once).

Only listed icons ship, so no icon library goes into the apps. To add one: copy its SVG from the
same Phosphor version into design/icons/phosphor/<style>/, add it to ICONS, re-run. CI re-runs
this and fails on any difference.
"""
import hashlib
import json
import math
import os
import sys
import xml.etree.ElementTree as ET

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from svgpath import normalise  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "design", "icons", "phosphor")
UI = os.path.join(ROOT, "android", "halite-ui-android", "src", "main")
OUT_KT = os.path.join(UI, "kotlin", "sh", "halite", "ui", "HaliteIcons.kt")
OUT_JSON = os.path.join(UI, "assets", "halite", "licences-icons.json")
APPLE = os.path.join(ROOT, "apple", "Sources", "HaliteUI")
OUT_SWIFT = os.path.join(APPLE, "HaliteIcons.swift")
OUT_SWIFT_JSON = os.path.join(APPLE, "Resources", "licences-icons.json")
VERSION = "2.1.1"

HALITE = os.path.join(ROOT, "design", "icons", "halite")
R, F = ("regular",), ("regular", "fill")
SUFFIX = {"regular": "", "fill": "Fill", "bold": "Bold"}

# (name, styles, Kotlin name, mirrored in right-to-left layouts, what it's for). A Fill twin is
# named <Kotlin name>Fill, a Bold one <Kotlin name>Bold. Everyday icons: ux/mobile
# mobile/components.md §10. Status glyphs: design foundations/icons.md (ux/web 6d454ea), the fixed
# set: Fill for outcomes, Regular for ongoing or neutral states, except running, which uses
# circle-half's Fill drawing everywhere (the solid half is the glyph's shape; Regular's hatching
# turns grey at 16 px). Android notification small icons: Fill, except offline, whose Fill is a
# solid disc that loses "empty": it uses the ring in Bold.
ICONS = [
    ("arrow-left", R, "ArrowLeft", True, "Back in a top bar (iOS keeps the system chevron, DM1)."),
    ("eye", R, "Eye", False, "Show a hidden value (\"Show …\")."),
    ("eye-slash", R, "EyeSlash", False, "Hide a shown value (\"Hide …\")."),
    ("gear-six", R, "GearSix", False, "Settings."),
    ("lock", R, "Lock", False, "Locked, and the Lock action."),
    ("plus", R, "Plus", False, "Add."),
    ("pencil-simple", R, "PencilSimple", False, "Edit, with the word \"Edit\" (Vault's row swipe)."),
    ("magnifying-glass", R, "MagnifyingGlass", False, "Search, in a top bar."),
    ("dots-three-vertical", R, "DotsThreeVertical", False, "More actions: a top bar's menu (Android)."),
    ("qr-code", R, "QrCode", False, "Scan a QR code (Vault's quick action and its Add screen)."),
    ("flashlight", F, "Flashlight", False, "The scanner's torch: Regular while off (\"Turn on torch\"), Fill while on (\"Turn off torch\")."),
    ("check-circle", F, "CheckCircle", False, "Status: succeeded, online (an outcome: Fill in the app)."),
    ("x-diamond", F, "XDiamond", False, "Status: failed, broken (an outcome: Fill in the app). Drawn here from Phosphor's diamond and x-circle."),
    ("question", F, "Question", False, "Status: lost (an outcome: Fill in the app)."),
    ("warning", F, "Warning", False, "Status: warning (an outcome: Fill in the app)."),
    ("clock", F, "Clock", False, "Status: sent, waiting (ongoing: Regular in the app)."),
    ("circle-half", F, "CircleHalf", False, "Status: running. Use the Fill drawing everywhere (the half-filled circle); the arc on top is drawn by the app, only when motion is allowed."),
    ("minus-square", F, "MinusSquare", False, "Status: rejected, busy, nothing ran (neutral: Regular in the app)."),
    ("circle", ("regular", "fill", "bold"), "Circle", False, "Status: offline (neutral: Regular in the app; Bold, not Fill, for a notification small icon)."),
    ("info", F, "Info", False, "Status: info (neutral: Regular in the app)."),
]

# Drawn here, not in Phosphor. Each is made from Phosphor parts by a function below.
COMPOSED = {"x-diamond"}
# Phosphor parts the composed icons are made from: vendored, not shipped as icons.
PARTS = [("diamond", F), ("x-circle", R)]


def svg_path(style, name):
    base = HALITE if name in COMPOSED else SRC
    return os.path.join(base, style, name + ("" if style == "regular" else "-" + style) + ".svg")


def phosphor_d(style, name):
    """The single path of a Phosphor SVG."""
    (d, _), = paths(style, name)
    return d


def x_outline(length, half_width=8.0, c=128.0):
    """
    Phosphor's x (as in x-circle) as one closed outline: two arms at 45°, `half_width` either
    side of their centre lines, round ends, arm tips (cap centres) `length` from the centre.
    One outline, not two overlapping arms, so a Fill twin can knock it out with even-odd.
    """
    def pt(x, y):
        return f"{x:.2f},{y:.2f}".replace(".00", "")
    d = []
    for k in range(4):
        th = math.radians(45 + 90 * k)
        dx, dy = math.cos(th), math.sin(th)
        rx, ry = dy, -dx  # the side facing the previous arm
        corner = (c + half_width * (dx + rx), c + half_width * (dy + ry))
        tip = (c + length * dx, c + length * dy)
        d.append(("M" if k == 0 else "L") + pt(*corner))
        d.append("L" + pt(tip[0] + half_width * rx, tip[1] + half_width * ry))
        d.append(f"A{half_width:g},{half_width:g},0,0,1," + pt(tip[0] - half_width * rx, tip[1] - half_width * ry))
    return "".join(d) + "Z"


def compose_x_diamond():
    """
    failed/broken (icons.md, option B): Phosphor's diamond with x-circle's own cross inside,
    unscaled: 16 wide, round ends, cap centres at (96,96)…(160,160), tips 53.3 from the centre,
    14.6 from the diamond's inner edge. (The same inset as x-circle's shrank the cross to a dot at
    16 px.) Regular: the diamond outline and the cross. Fill: the filled diamond with the cross
    knocked out (even-odd).
    """
    x = x_outline(32 * math.sqrt(2))
    out = {
        "regular": f'<path d="{phosphor_d("regular", "diamond")}{x}"/>',
        "fill": f'<path fill-rule="evenodd" d="{phosphor_d("fill", "diamond")}{x}"/>',
    }
    for style, body in out.items():
        write(svg_path(style, "x-diamond"),
              '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="currentColor">'
              "<title>x-diamond: drawn for Halite from Phosphor's diamond and x-circle (MIT). "
              "Generated by scripts/gen-icons.py; don't edit.</title>" + body + "</svg>\n")


def paths(style, name):
    """
    (path data, even-odd) for each path of one SVG: Phosphor's are a 256 grid of filled paths
    in currentColor.
    """
    root = ET.parse(svg_path(style, name)).getroot()
    if root.get("viewBox") != "0 0 256 256":
        raise SystemExit(f"{style}/{name}.svg: viewBox {root.get('viewBox')}, not Phosphor's 0 0 256 256")
    out = []
    for el in root.iter():
        tag = el.tag.split("}")[-1]
        if tag == "path":
            if el.get("fill-rule") not in (None, "evenodd") or el.get("transform") or el.get("fill") not in (None, "currentColor"):
                raise SystemExit(f"{style}/{name}.svg: a path with attributes this generator doesn't handle")
            out.append((el.get("d"), el.get("fill-rule") == "evenodd"))
        elif tag not in ("svg", "path", "title"):
            raise SystemExit(f"{style}/{name}.svg: a <{tag}> element; only <path> is handled")
    if not out:
        raise SystemExit(f"{style}/{name}.svg: no path")
    return out


def kotlin():
    lines = [
        "// GENERATED by scripts/gen-icons.py from design/icons/phosphor (Phosphor core " + VERSION + ", MIT). Don't edit.",
        "package sh.halite.ui",
        "",
        "import androidx.compose.ui.graphics.Color",
        "import androidx.compose.ui.graphics.PathFillType",
        "import androidx.compose.ui.graphics.SolidColor",
        "import androidx.compose.ui.graphics.vector.ImageVector",
        "import androidx.compose.ui.graphics.vector.PathParser",
        "import androidx.compose.ui.unit.dp",
        "",
        "/**",
        " * The suite's in-app icons (design D19: Phosphor, the one icon set on every platform), drawn",
        " * in the text colour by `Icon`. Each is built once, on first use.",
        " */",
        "object HaliteIcons {",
    ]
    for name, styles, kt, mirror, what in ICONS:
        for style in styles:
            ds = paths(style, name)
            prop = kt + SUFFIX[style]
            origin = "Halite" if name in COMPOSED else "Phosphor"
            lines.append(f"    /** {origin} {name} ({style}). {what} */")
            lines.append(f"    val {prop}: ImageVector by lazy {{")
            lines.append(f'        icon("{prop}", autoMirror = {"true" if mirror else "false"},')
            for d, even_odd in ds:
                lines.append(f'            {"evenOdd" if even_odd else "nonZero"}("{d}"),')
            lines.append("        )")
            lines.append("    }")
            lines.append("")
    lines += [
        "    private class P(val d: String, val type: PathFillType)",
        "",
        "    private fun nonZero(d: String) = P(d, PathFillType.NonZero)",
        "",
        "    private fun evenOdd(d: String) = P(d, PathFillType.EvenOdd)",
        "",
        "    private fun icon(name: String, autoMirror: Boolean, vararg paths: P): ImageVector {",
        "        val b = ImageVector.Builder(name, 24.dp, 24.dp, 256f, 256f, autoMirror = autoMirror)",
        "        for (p in paths) b.addPath(PathParser().parsePathString(p.d).toNodes(), pathFillType = p.type, fill = SolidColor(Color.Black))",
        "        return b.build()",
        "    }",
        "}",
        "",
    ]
    return "\n".join(lines)


def num(v):
    """A coordinate, to 3 decimals, without trailing zeros (the 256 grid needs no more)."""
    t = f"{round(v, 3):.3f}".rstrip("0").rstrip(".")
    return "0" if t in ("-0", "") else t


def commands(d):
    """Path data as absolute M/L/C/Z commands, space-separated."""
    out = []
    for c in normalise(d):
        out.append(c[0] + (" " + " ".join(num(v) for v in c[1:]) if len(c) > 1 else ""))
    return " ".join(out)


def swift():
    lines = [
        "// GENERATED by scripts/gen-icons.py from design/icons (Phosphor core " + VERSION + ", MIT). Don't edit.",
        "",
        "extension HaliteIcon {",
    ]
    for name, styles, kt, mirror, what in ICONS:
        for style in styles:
            prop = kt[0].lower() + kt[1:] + SUFFIX[style]
            origin = "Halite" if name in COMPOSED else "Phosphor"
            lines.append(f"    /// {origin} {name} ({style}). {what}")
            lines.append(f'    public static let {prop} = HaliteIcon("{kt + SUFFIX[style]}", mirrored: {"true" if mirror else "false"}, [')
            for d, even_odd in paths(style, name):
                lines.append(f'        .init(evenOdd: {"true" if even_odd else "false"}, "{commands(d)}"),')
            lines.append("    ])")
            lines.append("")
    lines += [
        "    /// Every icon, for tests and previews.",
        "    public static let all: [HaliteIcon] = [",
        *[f"        {kt[0].lower() + kt[1:] + SUFFIX[style]}," for _n, styles, kt, *_ in ICONS for style in styles],
        "    ]",
        "}",
        "",
    ]
    return "\n".join(lines)


def tidy(s):
    """The Rust tool's tidy(): \\n line ends, no trailing spaces, no blank lines at either end."""
    lines = [l.rstrip() for l in s.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    while lines and not lines[-1]:
        lines.pop()
    while lines and not lines[0]:
        lines.pop(0)
    return "\n".join(lines)


def notices():
    text = tidy(open(os.path.join(SRC, "LICENSE"), encoding="utf-8").read())
    tid = hashlib.sha256(text.encode("utf-8")).hexdigest()[:24]
    names = ", ".join(sorted({n for n, *_ in ICONS} - COMPOSED))
    drawn = ", ".join(sorted(COMPOSED))
    report = {
        "format": 1,
        "kind": "icons",
        "groups": [{
            "name": "Phosphor Icons",
            "licence": "MIT",
            "url": "https://github.com/phosphor-icons/core",
            "packages": [{
                "name": "@phosphor-icons/core",
                "version": VERSION,
                "licence": "MIT",
                "source": f"https://www.npmjs.com/package/@phosphor-icons/core/v/{VERSION}",
            }],
            "texts": [tid],
            "notes": [
                f"Converted to vector drawings: {names}.",
                f"Drawn for Halite from Phosphor's own shapes, under the same licence: {drawn}.",
            ],
        }],
        "texts": {tid: text},
    }
    return json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n"


def write(path, content):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(content)


if __name__ == "__main__":
    for name, styles, *_ in ICONS + [(n, s) for n, s in PARTS]:
        for style in styles:
            if name not in COMPOSED and not os.path.exists(svg_path(style, name)):
                raise SystemExit(f"{os.path.relpath(svg_path(style, name), ROOT)} is missing: copy it from Phosphor core {VERSION}")
    compose_x_diamond()
    write(OUT_KT, kotlin())
    write(OUT_JSON, notices())
    write(OUT_SWIFT, swift())
    write(OUT_SWIFT_JSON, notices())
    print(f"{os.path.relpath(OUT_KT, ROOT)}: {sum(len(s) for _, s, *_ in ICONS)} icons")
    print(f"{os.path.relpath(OUT_JSON, ROOT)}")
